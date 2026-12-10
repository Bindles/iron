# Auth crates: core, Axum and iron

Status: **first slice landed**. The core models, contracts, schema data, memory
store and core/iron schema parity test are in `crates/iron-auth-core`. The core
`Auth` service and the iron refactor are next; no adapter is implemented yet.
This page is the core/Axum/iron slice of
[the multi-framework product](AUTH_MULTI_FRAMEWORK.md). Read
[the auth manual](AUTH.md) for the current behaviour.

The first three hosts are:

| Host | Layer | What it adds |
|---|---|---|
| Any async Rust service | `iron-auth-core` | Rules, pages, tokens, TOTP, errors, traits |
| Axum | `iron-auth-axum` | `axum::Router`, `tower-sessions` adapter, extractor |
| iron | `iron::auth` module | `Database` store, `SessionStore` adapter, `install_auth` |

`iron-auth-sqlx` is a fourth, optional crate. It gives the Axum path a real SQL
store. Without it, an Axum app only has the core's in-memory store, which is for
tests and demos.

```text
                 iron-auth-core
                /       |       \
     iron-auth-axum  iron-auth-sqlx  iron::auth (module)
        |                |                |
  tower-sessions       sqlx          Database + SessionStore
```

## Why the iron layer is a module, not a crate

A separate `iron-auth-iron` crate would depend on `iron` for `Database` and
`SessionStore`. `iron` would then depend on that crate to keep
`Application::install_auth` and `ctx.current_user()`. That is a dependency
cycle.

The compatibility layer stays in `crates/iron/src/auth/`. It depends on
`iron-auth-core`. `iron` does not depend on `iron-auth-axum`; its router glue is
small and uses axum directly.

The old paths stay:

```rust
use iron::auth::{Auth, AuthConfig, AuthError, Mailer, PublicUser};
```

## `iron-auth-core`

The core has no axum, no tower, no SQL and no iron types. It has one job: apply
the auth rules to a store and a session.

### `AuthStore`

The store is the only place that reads or writes users, tokens and TOTP rows.
The interface is async because a SQL store is async.

```rust
#[async_trait]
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
    // TOTP step claim is a follow-up; see "Follow-up: TOTP replay".

    // Compound writes. Each one is a single transaction.
    async fn record_sign_in(&self, id: i64, patch: UserPatch,
        remember: Option<AuthToken>) -> Result<(), StoreError>;
    async fn set_password(&self, id: i64, patch: UserPatch)
        -> Result<(), StoreError>;
    async fn lock_account(&self, id: i64, patch: UserPatch)
        -> Result<(), StoreError>;
}
```

The compound methods are not convenience wrappers. They make the atomic rules
explicit:

- `consume_token` deletes the row and returns it in one operation. Two
  concurrent requests cannot both spend a reset link or a recovery code.
- `replace_tokens` deletes every old token for the user and purpose, then
  inserts the new set, in one transaction.
- `record_sign_in` updates the tracking columns and inserts the remember token
  together. A failed insert must not leave a signed-in session behind.
- `change_email` updates the address and revokes reset, confirmation, unlock and
  magic-link tokens in one transaction; remember tokens stay.
- `set_password` updates the hash and `session_version`, and deletes remember
  tokens, in one transaction.
- `lock_account` records the lock and revokes remember tokens together.

`claim_totp_step` is not in the first cut. It arrives with the TOTP follow-up
below.

`UserPatch` carries only the columns that change. This keeps a sign-in from
overwriting a password reset that happened at the same time.

```rust
#[derive(Clone, Default)]
pub struct UserPatch {
    pub email: Option<String>,
    pub encrypted_password: Option<String>,
    pub confirmed_at: Option<String>,
    pub failed_attempts: Option<i64>,
    pub locked_at: Option<String>,
    pub sign_in_count: Option<i64>,
    pub current_sign_in_at: Option<String>,
    pub last_sign_in_at: Option<String>,
    pub current_sign_in_ip: Option<String>,
    pub last_sign_in_ip: Option<String>,
    pub session_version: Option<i64>,
    pub oauth_provider: Option<String>,
    pub oauth_subject: Patch<String>,
}

pub enum Patch<T> {
    Keep,
    Set(T),
    Clear,
}
```

`StoreError` has three cases:

```rust
pub enum StoreError {
    DuplicateEmail,
    Conflict(&'static str),
    Backend(String),
}
```

`DuplicateEmail` becomes the `email` field error. `Backend` becomes the generic
"temporarily unavailable" error and keeps its detail for logs. The core never
shows a database message to a client.

Use `set_password` for password changes. It also revokes remember tokens.
`update_user` is for the other columns. A store must not use `update_user` to
change a password, because that would skip the revocation. Use `change_email`
for an address change, because it also revokes the old address's links.

### `Session`

The core does not own a session store. It receives one session per request.

```rust
#[async_trait]
pub trait Session: Send {
    async fn get(&self, key: &str) -> Result<Option<String>, SessionError>;
    async fn set(&mut self, key: &str, value: String) -> Result<(), SessionError>;
    async fn remove(&mut self, key: &str) -> Result<Option<String>, SessionError>;
    async fn regenerate(&mut self) -> Result<(), SessionError>;
    async fn destroy(&mut self) -> Result<(), SessionError>;
    fn csrf_token(&self) -> &str;
}
```

`SessionError` has one case: `Backend(String)`. The core turns it into a 500 and
keeps the detail for logs.

`regenerate` has one meaning: a new session id and a new CSRF token. The iron
adapter calls `Session::regenerate`; the axum adapter calls
`tower_sessions::Session::cycle_id` and writes a new CSRF token. The core keeps
the rule that a sign-in rotates both.

The session keys stay the same:

| Key | Value |
|---|---|
| `auth.user_id` | Signed-in user id |
| `auth.session_version` | Version captured at sign-in |
| `auth.signed_in_at` | Unix time of sign-in |
| `auth.totp_user_id` | Pending second-factor user id |
| `auth.totp_version` | Version captured at the challenge |
| `auth.totp_started` | Challenge start time |
| `auth.totp_remember` | Whether remember-me was requested |
| `auth.totp_ip` | Bound client address |
| `auth.totp_attempts` | Bad codes so far |
| `auth.csrf` | CSRF token, in the axum adapter |

### `Auth`

The core service has no database or session store fields.

```rust
pub struct Auth { /* Arc<Inner> */ }

impl Auth {
    pub fn new(store: Arc<dyn AuthStore>, config: AuthConfig,
        cookies: CookieConfig) -> AuthResult<Auth>; // uses NoopMailer
    pub fn new_with_mailer(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
        mailer: Arc<dyn Mailer>,
    ) -> AuthResult<Auth>;

    pub fn config(&self) -> &AuthConfig;
    pub fn remember_cookie_name(&self) -> String;

    // The current public service surface, with the same names.
    pub async fn register(&self, email: &str, password: &str,
        confirmation: &str) -> AuthResult<PublicUser>;
    pub async fn sign_in(&self, email: &str, password: &str, remember: bool,
        ip: Option<&str>, session: &mut dyn Session) -> AuthResult<SignIn>;
    pub async fn current_user(&self, session: &dyn Session)
        -> AuthResult<Option<PublicUser>>;
    // ... reset, confirm, unlock, magic, TOTP, account edits, Google.

    // One HTTP state machine for every adapter.
    pub async fn handle(&self, request: RequestData, session: &mut dyn Session)
        -> Reply;
}
```

`Auth::handle` owns the route table, CSRF check, page rendering, JSON shaping
and security headers. It does not read a socket, a cookie or a header. The
adapter does that and passes a `RequestData`.

```rust
pub struct RequestData {
    pub method: Method,          // Get, Head, Post, ...
    pub path: String,            // relative to path_prefix, e.g. "/login"
    pub params: Params,          // flat form or JSON fields
    pub wants_json: bool,
    pub csrf_submitted: Option<String>,
    pub client_ip: Option<String>,
    pub remember_token: Option<String>,
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    pub cookies: Vec<Cookie>,
    pub body: Body,
}

pub enum Body {
    Empty,
    Html(String),
    Json(serde_json::Value),
}

pub struct Cookie {
    pub name: String,
    pub value: String,
    pub max_age: Option<i64>,
    pub path: String,
    pub http_only: bool,
    pub secure: bool,
    pub same_site: SameSite,
}
```

`Reply` carries only the remember cookie. The session cookie belongs to the
session adapter; it is written after `handle` returns.

### Config and errors

`AuthConfig` moves to the core unchanged. The session cookie name is a separate
argument, so apps that build `AuthConfig` with a literal do not break:

```rust
pub struct CookieConfig {
    pub session_name: String,
}
```

`Auth::remember_cookie_name()` derives `{cookies.session_name}_remember`. The
iron adapter sets `session_name` from `SessionStore::cookie_name()`. An Axum app
sets it to the same name it passes to `SessionManagerLayer`. If the two names
differ, the remember cookie is written under the wrong name. This is one
invariant, documented in the Axum example.

`AuthError` uses `http::StatusCode`, not `iron::http::Status`. It keeps
`message`, `fields` and `internal_detail`. The iron compatibility layer wraps
it and exposes `status() -> iron::http::Status`.

### Memory implementations

`iron-auth-core` ships `MemoryStore` and `MemorySession` for tests and demos.
They use a mutex over `BTreeMap` data, assign user ids, and implement every
atomic method under one lock. They are not for production, because they do not
survive a restart and do not share state between processes.

### The core service

`Auth` is the adapter-facing service. It owns the rules and calls only the
`AuthStore` and `Session` traits. It is the Week 2 deliverable; the first slice
has the contracts, not the service.

```rust
pub struct Auth { /* Arc<Inner> */ }

impl Auth {
    pub fn new(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
    ) -> Self;
    pub fn with_mailer(self, mailer: Arc<dyn Mailer>) -> Self;

    pub async fn handle(&self, request: RequestData, session: &mut dyn Session)
        -> Reply;

    pub async fn register(&self, email: &str, password: &str, confirmation: &str)
        -> AuthResult<PublicUser>;
    pub async fn sign_in(
        &self, email: &str, password: &str, remember: bool,
        ip: Option<&str>, session: &mut dyn Session,
    ) -> AuthResult<SignIn>;
    pub async fn sign_in_totp(
        &self, code: &str, ip: Option<&str>, session: &mut dyn Session,
    ) -> AuthResult<SignIn>;
    pub async fn current_user(&self, session: &dyn Session)
        -> AuthResult<Option<PublicUser>>;
    pub async fn sign_out(
        &self, user: Option<&PublicUser>, session: &mut dyn Session,
    ) -> AuthResult<()>;

    pub async fn request_password_reset(&self, email: &str) -> AuthResult<()>;
    pub async fn reset_password(
        &self, token: &str, password: &str, confirmation: &str,
        session: &mut dyn Session,
    ) -> AuthResult<PublicUser>;
    pub async fn confirm(&self, token: &str) -> AuthResult<PublicUser>;
    pub async fn resend_confirmation(&self, email: &str) -> AuthResult<()>;
    pub async fn request_unlock(&self, email: &str) -> AuthResult<()>;
    pub async fn unlock(&self, token: &str) -> AuthResult<PublicUser>;
    pub async fn request_magic_link(&self, email: &str) -> AuthResult<()>;
    pub async fn magic_sign_in(
        &self, token: &str, remember: bool, ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn>;

    pub async fn begin_totp(&self, user_id: i64) -> AuthResult<(String, String)>;
    pub async fn confirm_totp(&self, user_id: i64, code: &str)
        -> AuthResult<Vec<String>>;
    pub async fn disable_totp(&self, user_id: i64, code: &str) -> AuthResult<()>;
    pub async fn regenerate_totp_recovery_codes(
        &self, user_id: i64, code: &str,
    ) -> AuthResult<Vec<String>>;

    pub async fn change_email(
        &self, user_id: i64, email: &str, password: &str,
    ) -> AuthResult<PublicUser>;
    pub async fn change_password(
        &self, user_id: i64, current: &str, password: &str,
        confirmation: &str,
    ) -> AuthResult<()>;
    pub async fn disconnect_google(&self, user_id: i64) -> AuthResult<()>;
}
```

The Google methods mirror the current iron signatures and are compiled only with
the `oauth` feature. `AuthError` uses `http::StatusCode`, keeps a client-safe
message and field errors, and exposes `internal_detail()` for logs only.

`handle` is the route state machine. It parses the neutral `RequestData`, calls
the service methods, and returns a `Reply`. It does not know which framework
sent the request.

## `iron-auth-axum`

The crate is thin. It turns an `axum::Request` into `RequestData`, calls
`Auth::handle`, and writes the `Reply`.

```rust
pub fn router(auth: Auth) -> axum::Router;

pub struct CurrentUser(pub Option<PublicUser>);
```

The host adds the session layer. The router needs a
`tower_sessions::Session` in the request extensions.

```rust
use axum::{routing::get, Router};
use iron_auth_core::{Auth, AuthConfig, CookieConfig};
use iron_auth_axum::router;
use tower_sessions::SessionManagerLayer;
use tower_sessions_sqlx_store::SqliteStore as SessionStore;

// pool is the app's SQLx pool.
let session_store = SessionStore::new(pool.clone());
let sessions = SessionManagerLayer::new(session_store)
    .with_name("_app_session")
    .with_secure(true);

// auth_store implements AuthStore; mailer implements Mailer.
let config = AuthConfig::default();
let cookies = CookieConfig { session_name: "_app_session".to_string() };
let auth = Auth::new_with_mailer(auth_store, config, cookies, mailer)?;

let app = Router::new()
    .merge(router(auth))
    .layer(sessions)
    .route("/dashboard", get(dashboard)); // app route
```

Rules:

- The router never creates a session layer. The host owns the store, the cookie
  flags and the expiry.
- A missing session layer is a startup error in the example and a 500 in a
  request. It is never a silent anonymous session.
- The body cap is 64 KiB, as today. A larger body is `413`.
- `ConnectInfo<SocketAddr>` supplies the client address. A forwarded header is
  used only when the host configures it.
- `CurrentUser` is an extractor over `Auth` state and `Session`. It calls
  `Auth::current_user`. It is optional; a handler can call the service itself. It
  works on routes that have `Auth` as state; the auth router does. An app route
  can add the same state or call the service.

The crate re-exports `tower_sessions` so the host cannot mix two versions.

`axum-login` is not a dependency. It models "logged in or not"; the auth layer
has a pending TOTP state and its own lockout, confirmation and session-version
rules. A later feature can add an optional `axum-login` bridge.

## `iron-auth-sqlx`

The SQLx crate gives the Axum path a real store:

```rust
pub struct SqliteStore { /* sqlx::SqlitePool */ }
pub struct PostgresStore { /* sqlx::PgPool */ }
pub struct MySqlStore { /* sqlx::MySqlPool */ }

impl SqliteStore {
    pub fn new(pool: sqlx::SqlitePool) -> Self;
}
```

Each type implements `AuthStore`. Each backend ships its own SQL because
placeholders, upserts and `RETURNING` differ:

| Backend | `consume_token` | `replace_tokens` |
|---|---|---|
| SQLite | `DELETE ... RETURNING` | transaction |
| PostgreSQL | `DELETE ... RETURNING` | transaction |
| MySQL | `SELECT ... FOR UPDATE` + `DELETE` in a transaction | transaction |

The follow-up adds `claim_totp_step` to each backend. It uses a conditional
`UPDATE ... WHERE last_used_step IS NULL OR last_used_step < ?` and returns the
number of changed rows. One winner, no read-then-write window.

Migrations are SQL files:

```text
migrations/sqlite/0001_auth.sql
migrations/postgres/0001_auth.sql
migrations/mysql/0001_auth.sql
```

The follow-up adds `0002_totp_step.sql` to each backend.

The app runs them, not the library:

```rust
iron_auth_sqlx::sqlite::MIGRATOR.run(&pool).await?;
```

`MIGRATOR` is a `sqlx::migrate::Migrator` built with `sqlx::migrate!` at compile
time. The app can also copy the SQL into its own migrator. The crate never runs
a migration on construction.

## `iron` compatibility layer

The current public surface stays. The 45 tests and the demo are the behaviour
gate; the external API fixture is the signature gate and lands in Phase 1. An
in-crate test can pass after a signature change, so the fixture is not optional.

The module keeps these public exports:

| Export | Notes |
|---|---|
| `Auth`, `AuthResult`, `SignIn` | Service and return types |
| `AuthConfig`, `TotpConfig` | Policy |
| `AuthError` | Wrapped core error |
| `PublicUser` | JSON-safe user |
| `Mailer`, `Email`, `MemoryMailer` | Mail interface |
| `router`, `migration`, `migrations` | Router and migrations |
| `totp_code` | Test and CLI helper |
| `GoogleApi`, `GoogleOAuth`, `GoogleProfile` | With `oauth` |

| Group | Methods |
|---|---|
| Constructors | `new`, `new_with_mailer`, `new_with_google` |
| Reads | `config`, `database`, `sessions`, `remember_cookie_name` |
| Registration | `register` |
| Sign-in and out | `sign_in`, `current_user`, `resume`, `revoke_remember_token`, `sign_out` |
| Recovery | `request_password_reset`, `reset_password` |
| Confirmation | `confirm`, `resend_confirmation` |
| Unlock | `request_unlock`, `unlock` |
| Magic links | `request_magic_link`, `magic_sign_in` |
| TOTP | `sign_in_totp`, `begin_totp`, `confirm_totp`, `disable_totp`, `regenerate_totp_recovery_codes` |
| Account | `change_email`, `change_password`, `disconnect_google` |
| Google | `google_authorize_url`, `google_sign_in`, `google_callback` |
| Router and migrations | `router`, `migration`, `migrations` |

The 45 tests cover the main groups. The external fixture will type-check every
public path, including the `oauth` feature; it is scheduled with the Phase 1
Axum demo, not claimed as done.

### `Auth`

`Auth::new` keeps its signature:

```rust
let auth = Auth::new(db, sessions, config)?;
let router = auth.router();
```

`Auth::new_with_mailer` and `Auth::new_with_google` keep their signatures.
Inside, `Auth` holds:

```rust
pub struct Auth {
    core: Arc<iron_auth_core::Auth>,
    db: Database,
    sessions: Arc<SessionStore>,
}
```

The constructor builds `IronStore` over `db`, clones the session store, and
passes `CookieConfig { session_name: sessions.cookie_name().to_string() }` to
the core.

The service methods mirror the core and adapt the session:

```rust
pub async fn current_user(&self, session: &Session)
    -> Result<Option<PublicUser>>;
pub async fn sign_in(&self, email: &str, password: &str, remember: bool,
    ip: Option<&str>, session: &mut Session) -> Result<SignIn>;
```

`IronSession<'a>` implements the core `Session` trait over `&mut Session`.
`current_user` uses `IronSession<'_>` over `&Session`; `sign_in` uses the
mutable form. The methods are boilerplate, not policy.

`Auth::router()` keeps its return type. The handler:

1. loads iron's `Session` from `SessionStore` using the request cookie;
2. parses the form or JSON body and the CSRF field or header;
3. reads the remember cookie and the client address;
4. calls `core.handle`;
5. commits the session to the response;
6. writes the `Reply` headers, cookies and body.

The core `handle` loads the current user, resumes a remember cookie, clears a
stale session, and clears an invalid remember cookie. The adapter only loads the
session and parses the request; it does not decide who is signed in.

That glue is about 250 lines. The route table and pages are in the core. The
current 1,304-line `http.rs` does not move as one file. The free function
`iron::auth::router(&auth)` stays as a thin alias for `Auth::router()`.

### Errors and mail

`iron::auth::AuthError` stays a public type with `status() ->
iron::http::Status`, `message()`, `fields()` and `internal_detail()`. The public
constructors stay too. It wraps the core error and maps the status. The service
methods return this type.

`iron::auth::Mailer` keeps its current signature, including
`iron::Result<()>`. `Auth::new_with_mailer` wraps it in `IronMailer`, which
implements the core trait. `MemoryMailer` implements both traits. `Email` is
re-exported from the core and keeps its fields.

### Application and controllers

`Application::install_auth`, `install_auth_with_mailer`, `auth()` and
`Context::current_user()` keep their signatures. `install_auth` adds
`auth.migrations()` and mounts `auth.router()`.

`Auth::migration()` and `Auth::migrations()` stay at their current shapes.
`migration()` returns the first; `migrations()` returns the two below. The free
functions `iron::auth::migration()` and `iron::auth::migrations()` stay too. The
TOTP follow-up adds `all_migrations()`; it does not change `migrations()`.

### Iron migrations

The iron layer converts the core schema into `orm::Migration` values:

| Migration | Tables |
|---|---|
| `20261208000001 create_auth` | `users`, `auth_tokens` |
| `20261210000001 create_auth_totp` | `auth_totp` |

The follow-up adds `20261212000001 add_totp_last_used_step`.

`Application::migrate()` runs them. The app still runs the migrations; install
does not. After the follow-up, `install_auth` registers `all_migrations()`.

## Migration ownership

| Artifact | Owner | Format | Who runs it |
|---|---|---|---|
| Schema contract | `iron-auth-core` | Rust data (`Table`, `Column`, `Index`) | Nobody |
| `users`, `auth_tokens`, `auth_totp` | `iron` auth module | `orm::Migration` | `Application::migrate()` |
| Same tables | `iron-auth-sqlx` | SQL files per backend | The app's `MIGRATOR` |
| Auth routes | `iron-auth-axum` | No schema | Nobody |

### Schema contract

The core defines the tables as data. It does not use `iron::orm::Schema`.

```rust
pub struct Table {
    pub name: &'static str,
    pub columns: &'static [Column],
    pub indexes: &'static [Index],
}
pub struct Column {
    pub name: &'static str,
    pub kind: ColumnKind,
    pub nullable: bool,
    pub primary_key: bool,
}
pub enum ColumnKind { BigInt, Integer, Text, Timestamp }
pub struct Index {
    pub columns: &'static [&'static str],
    pub unique: bool,
}
pub const SCHEMA: &[Table] = &[ /* users, auth_tokens, auth_totp */ ];
```

The iron adapter turns `SCHEMA` into `Schema::create_table` calls. The SQLx
crate either renders its SQL files from `SCHEMA` or keeps hand-written SQL and
compares it. The test compares all three.

Rules:

1. **The core never opens a connection.** It defines the schema as data and
   nothing else.
2. **The host runs the migration.** `install_auth` registers migrations; it does
   not apply them. `SqliteStore::new` does not migrate. A library that silently
   changes a database is not acceptable.
3. **`auth_tokens` and `auth_totp` are auth-owned.** The app must not edit them.
   Every new column is additive and versioned.
4. **`users` is the auth user table.** The app may add columns. The auth columns
   are required. An app with a different user table implements `AuthStore` for
   it; the built-in stores do not guess.
5. **The schema is one contract.** `crates/iron/tests/auth_schema_parity.rs`
   compares the core schema with the iron migrations today: table, column,
   type, nullability, primary key and index names. The SQLx SQL comparison lands
   with the SQLx store. Drift fails the build.
6. **Pick one migration owner per database.** The iron migrations and the SQLx
   migrations create the same tables. Run one set, not both. Moving an existing
   iron database to the SQLx store means keeping the tables and recording the
   SQLx migration as already applied; the schema matches, but the migration
   history does not.
7. **An existing `users` table works by columns, not by name alone.** It must
   have the auth columns and an `id` key. The app adds the columns with its own
   migration and records the auth migration as already applied. A different
   table name or key needs a custom `AuthStore`; the built-in SQLx store is not
   configurable.

### Tables

| Table | Columns | Indexes |
|---|---|---|
| `users` | `id`, `email`, `encrypted_password`, `confirmed_at`, `failed_attempts`, `locked_at`, `sign_in_count`, `current_sign_in_at`, `last_sign_in_at`, `current_sign_in_ip`, `last_sign_in_ip`, `session_version`, `oauth_provider`, `oauth_subject`, `created_at`, `updated_at` | Unique `email`; unique `oauth_subject` |
| `auth_tokens` | `id`, `user_id`, `purpose`, `digest`, `expires_at`, `created_at`, `updated_at` | Unique `digest`; index `(user_id, purpose)` |
| `auth_totp` | `id`, `user_id`, `secret`, `enabled_at`, `created_at`, `updated_at` | Unique `user_id` |

These are the current tables. The follow-up adds the nullable
`auth_totp.last_used_step`; see below.

### Follow-up: TOTP replay

The refactor keeps the current schema. A separate follow-up closes a replay gap:
the current TOTP check accepts the same code more than once inside one step
either side of now. The code is valid for up to 90 seconds, and a second sign-in
can use it again.

The follow-up adds `last_used_step` to `auth_totp` and a `claim_totp_step`
method to `AuthStore`:

```rust
async fn claim_totp_step(&self, user_id: i64, step: u64)
    -> Result<bool, StoreError>;
```

The core's TOTP check returns the matched step:

```rust
fn verify_totp(secret: &str, code: &str, now: i64, config: &TotpConfig)
    -> Option<u64>;
```

`claim_totp_step` accepts that step only when it is newer than the stored one.
The store uses one conditional update. Two concurrent requests with the same
code: one gets `true`, the other gets `false`. The second is rejected as an
invalid code, so the response does not reveal a replay.

Every successful TOTP check claims the step: sign-in, enrollment, disabling the
factor and regenerating recovery codes. A code just used for enrollment cannot
immediately sign in.

The follow-up adds a third iron migration and `0002_totp_step.sql` for SQLx.
`install_auth` switches to `all_migrations()`, which returns all three. The 45
tests run before and after. This is a security fix, not a new feature, and it
does not block the refactor.

## Test matrix

The 45 current auth tests stay as the compatibility suite. Their cases and
assertions do not change. A few setup helpers may read through the store instead
of the ORM model. They drive the real iron router with cookies; they are the
compatibility proof. New suites cover the core and the other adapters.

| Suite | Runs against | What it proves |
|---|---|---|
| Core unit | No I/O | Password rules, email normalization, token digests, TOTP RFC vector, config checks, page HTML |
| Core service | `MemoryStore` + `MemorySession` | The same 45 behaviours with no iron, database or axum |
| Store contract | `MemoryStore`, `IronStore` on all five `Database` adapters, `SqliteStore`, `PostgresStore`, `MySqlStore` | Atomic consume, replace, rollback on a failed compound write, schema agreement |
| HTTP parity | iron router and axum router | Same routes, statuses, cookies, JSON, CSRF, headers and body cap |
| Iron compatibility | `Application` + iron `Database` + `SessionStore` | `install_auth`, `ctx.current_user`, `Auth::new(db, sessions, config)`, migrations |
| Axum adapter | `tower-sessions` memory and SQLx stores | Session layer, missing layer, cookie flags, `CurrentUser` |
| SQLx adapter | SQLite, PostgreSQL, MySQL | Migrations, unique email, concurrent consume |
| Security regressions | Both adapters and every store | TOTP replay (follow-up), concurrent recovery code, session fixation, CSRF, enumeration, token replace |
| Public API fixture | A crate outside `iron` | Uses `iron::auth` as an external user, destructures `Auth::migrations()`, builds an exhaustive `AuthConfig`, calls each method group |
| Build matrix | Every feature combination | Core has no axum, iron or SQL; iron works without SQL drivers |

The public API fixture is the signature gate. The 45 in-crate tests cannot catch
a public type or array-length change. The iron store contract runs against
memory, JSON, SQLite, PostgreSQL and MySQL; the three SQL adapters run in CI. A
SQL-only bug cannot pass on memory.

### Store contract cases

Run the same cases against every `AuthStore`:

1. Insert a user, then find by id, email and OAuth subject.
2. A second user with the same email returns `DuplicateEmail`.
3. `update_user` changes only the fields in the patch.
4. `replace_tokens` removes the old token and inserts the new one.
5. `find_token` returns the row; `consume_token` returns it once, then `None`.
6. Two concurrent `consume_token` calls: exactly one gets the row.
7. `delete_tokens` returns the count; `count_tokens` matches.
8. `record_sign_in` updates tracking and inserts the remember token in one
   transaction.
9. `set_password` changes the hash and version and deletes remember tokens.
10. `lock_account` records the lock and deletes remember tokens.
11. A failure in the second write of `record_sign_in`, `set_password`,
    `lock_account` or `replace_tokens` rolls back the first. A test wrapper
    fails a chosen call.
12. The schema has the expected tables, columns and indexes.

The reset and recovery-code tests use case 6 with two tasks and a barrier. A
test that only calls the store twice in sequence does not prove atomicity.

`consume_token` filters by digest and purpose. The digest is unique, so it does
not need a user id. A store that cannot enforce the unique digest must add the
user id.

The refactor's store contract stops at case 12. The TOTP follow-up adds cases
for a newer step, an older step and two concurrent claims.

### HTTP parity cases

Run every case against both routers:

1. `GET /auth` redirects to sign-in or the post-sign-in path.
2. `GET /auth/login` returns HTML with a CSRF field.
3. `POST /auth/register` returns `303` and a session cookie.
4. Duplicate registration returns `422` with an `email` field error.
5. `POST /auth/login` returns `303`; a wrong password returns one generic
   `401`.
6. A state-changing POST without CSRF returns `422`.
7. `POST /auth/logout` destroys the session and clears the cookie.
8. A reset request answers the same for a known and an unknown email.
9. `GET /auth/password/reset` with a bad token returns `422`.
10. Confirmation, unlock and magic links work once and expire.
11. `GET /auth/session` returns `{ "user": ..., "csrf_token": ... }`.
12. A TOTP account gets `totp_required: true` before a session exists.
13. `GET /auth/account` requires a session.
14. Email, password and Google account edits keep their rules.
15. Every auth response has `Cache-Control: no-store`, `Referrer-Policy:
    no-referrer`, `X-Frame-Options: DENY` and the CSP.
16. A body over 64 KiB returns `413`.
17. `HEAD` returns headers and no body.
18. An unknown path returns `404`; a wrong method returns `405`.
19. The session cookie is `HttpOnly` and `SameSite=Lax`; `Secure` when
    configured.
20. The remember cookie is set, rotated and cleared at the right times.
21. Google start redirects with `state` and PKCE; the callback signs in; a bad
    `state` is rejected.
22. A recovery code signs in once and cannot be reused.
23. A JSON request with `X-CSRF-Token` succeeds; without it, `422`.
24. A remembered browser resumes after the session expires.
25. A timed-out session is rejected on the next request.

The assertions come from one shared case table. The iron case uses
`Application::call`; the axum case uses `tower::ServiceExt::oneshot`. Both see
the real router, not a mock of it.

### Feature matrix

```bash
cargo test -p iron-auth-core --all-features
cargo test -p iron-auth-axum
cargo test -p iron-auth-axum --features oauth
cargo test -p iron-auth-sqlx --features sqlite
cargo test -p iron-auth-sqlx --features postgres   # CI service
cargo test -p iron-auth-sqlx --features mysql      # CI service
cargo test -p iron --no-default-features --features auth
cargo test -p iron --features auth,oauth
cargo test --workspace
cargo tree -p iron-auth-core   # no axum, iron, sqlx or tower-sessions
```

Also:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo doc --workspace --no-deps` with `RUSTDOCFLAGS="-D warnings"`
- the MSRV check at `1.89`
- `examples/auth-demo` unchanged
- the 45 auth cases unchanged; a few helpers may read through the store
- `cargo test -p iron-auth-api-fixture`

## Compatibility rules

- Keep every `iron::auth` path and method signature.
- Keep the routes, field names, JSON shapes, cookie names, status codes and
  security headers.
- Keep the Argon2id parameters, the token digest format, the TOTP algorithm and
  the session keys.
- Keep `Auth::new(db, sessions, config)` and `auth.router()`.
- Keep `Application::install_auth` and `ctx.current_user()`.
- Keep the two existing migrations in the refactor. The TOTP step migration is
  a separate follow-up.
- Keep the Go contract untouched. This split is Rust-only.

## Non-goals

- Passkeys and WebAuthn.
- An administrator UI.
- A provider table beyond optional Google.
- SMS, push or hardware keys.
- A background mail queue in the auth crates.
- Automatic migrations.
- New auth features during the split.
- Changing the Go implementation or its schema.

## Delivery order

1. **Store spike (3–5 days).** Add `AuthStore` and `Session` traits in a branch.
   Implement them over iron's `Database` and `Session`. Run the 45 tests
   unchanged. This proves the interface before any crate moves.
2. **Core (2–2.5 weeks).** Move config, errors, models, pages, service, TOTP and
   OAuth. Add `MemoryStore` and `MemorySession`. Port the service tests.
3. **Axum (1.5 weeks).** Add `router`, the `tower-sessions` adapter and
   `CurrentUser`. Build the HTTP parity harness.
4. **SQLx (2–2.5 weeks).** Add the three stores, the SQL migrations and the
   store contract tests.
5. **Iron compatibility (1–1.5 weeks).** Add the `Auth` wrapper, the error and
   mail adapters, the router glue, and keep the 45 tests green.
6. **Follow-up: TOTP step (0.5 week, after the refactor).** Add the column, the
   claim method, the third migration, `all_migrations()` and the replay tests.
   This is not part of the compatibility gate.

The slowest parts are the store contract and the compatibility wrapper, not the
router. The current pages, messages and rules already exist; the work is moving
them behind interfaces without changing what a user sees.

## Decisions taken

1. The iron layer is a module in the `iron` crate, not a separate crate. A
   crate would create a dependency cycle.
2. The core owns the rules and the schema contract. Each adapter owns the
   migration format and the runner.
3. `users` remains the auth user table. The app may add columns; another table
   needs a custom `AuthStore`.
4. The refactor keeps every current feature and the current schema. TOTP replay
   protection is a separate follow-up with a third migration.
5. The 45 current tests are the compatibility gate. They are not replaced by
   core tests; both run.
6. No adapter runs a migration on construction. The app always runs it.
