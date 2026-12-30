# Auth crates: core, HTTP, Axum, Actix, Poem, Rocket, SQLx and iron

Status: **Phase 1 core, typed decisions, passkey ceremonies and four native
adapters are in the tree; the passkey UI is not wired into the main router.**
The core `Auth` service, the typed `Principal`/`Decision` API, the neutral
`iron-auth-http` seam, the `iron-auth-passkey` ceremony crate, the
`iron-auth-axum` adapter, the full `iron-auth-actix`, `iron-auth-poem` and
`iron-auth-rocket` browser-route adapters with their bearer seams, the runnable
`auth-axum`, `auth-actix`, `auth-poem` and `auth-rocket` demos and the
core-backed `iron::auth` service are in the tree. The surface covers
registration, password and Google sign-in/out, server-side sessions,
remember-me, CSRF, reset, confirmation, unlock, magic links, TOTP, account
editing, scoped API tokens, durable audit events and the JSON session endpoint.
The Axum, Actix, Poem, Rocket and iron adapters pass the HTTP parity checks, and
`crates/iron-auth-api-fixture` type-checks the external service surface.
`iron-auth-sqlx` adds SQLite, PostgreSQL and MySQL stores with SQL migrations,
store contract tests and schema parity checks (SQLx 0.9.1, Rust 1.94). This
page is the core/Axum/Actix/Poem/Rocket/SQLx/iron slice of
[the multi-framework product](AUTH_MULTI_FRAMEWORK.md). Read
[the auth manual](AUTH.md) for the current behaviour.

The hosts and the shared HTTP seam are:

| Host | Layer | What it adds |
|---|---|---|
| Any async Rust service | `iron-auth-core` | Rules, pages, hashing, errors, traits |
| Any HTTP host | `iron-auth-http` | Neutral status, headers, cookies, security headers, body bytes and challenge rendering |
| Passkey hosts | `iron-auth-passkey` | WebAuthn registration/authentication, store trait, last-factor and step-up guards |
| Axum | `iron-auth-axum` | `axum::Router`, `tower-sessions` bridge, current-user helper |
| Actix Web | `iron-auth-actix` | `scope(auth)`, `actix-session` bridge, `CurrentUser`, `current_user`; native bearer extractor, `FromRequest` principal, `Next` middleware and challenge response |
| Poem | `iron-auth-poem` | `route(auth)`, `poem::session` bridge, `CurrentUser`, `current_user`; native bearer extractor and challenge response |
| Rocket | `iron-auth-rocket` | `routes(auth)`, `Fairing`/`RocketSessions` bridge over a private cookie, `CurrentUser` request guard, `current_user`; native bearer guard and challenge response |
| iron | `iron::auth` module | Core-backed adapter over iron's `Database` and `SessionStore` |

`iron-auth-sqlx` is the optional store crate. It gives the Axum path a real SQL
store on SQLite, PostgreSQL or MySQL. Without it, an Axum app only has the
core's in-memory store, which is for tests and demos.

```text
                         iron-auth-core
                        /              \
                iron-auth-http     iron-auth-sqlx
                        |
                  iron-auth-axum
                        |
                  tower-sessions

iron::auth (module) ── iron-auth-core
        |
  Database + SessionStore
```

`iron-auth-http` owns the rules every adapter shares: the content type for an
HTML or JSON reply, `Set-Cookie` rendering, the four auth security headers and
`HEAD` body suppression. The Axum adapter now wraps those neutral bytes in its
own body type; it no longer keeps a second copy of those rules.

## Why the iron layer is a module, not a crate

A separate `iron-auth-iron` crate would depend on `iron` for `Database` and
`SessionStore`. `iron` would then depend on that crate to keep
`Application::install_auth` and `ctx.current_user()`. That is a dependency
cycle.

The adapter stays in `crates/iron/src/auth/`. It depends on
`iron-auth-core`. `iron` does not depend on `iron-auth-axum`; its router glue is
small and uses axum directly.

The old paths stay:

```rust
use iron::auth::{Auth, AuthConfig, AuthError, Mailer, PublicUser};
```

### Phase 1 iron adapter

The iron path swaps the public `Auth` onto the core; the old duplicate service
is gone:

```rust
use iron::auth::Auth;

let auth = Auth::new(db, sessions, config)?;
let router = auth.router();
```

- The mail bridge forwards both bodies of `Email`: the plain-text `body` and the
  optional HTML `html`. `AuthConfig::locale` flows to the core's built-in
  `iron-i18n` auth mail catalogs, and `Auth::with_mail_translations` merges an
  application catalog over the built-ins (a missing key falls back to the
  built-in catalog for that locale, then English), so iron, Axum, Actix, Poem
  and Rocket send the same translated text and HTML.
- `IronStore` implements the core `AuthStore` over `orm::Database`. The rare
  all-or-nothing writes run in one database transaction: insert, email change,
  password change, token replace/consume and TOTP upsert. Sign-in, lockout and
  below-threshold failed attempts use single-row or ordered writes with
  compensation, because iron's `Database::transaction` snapshots the whole
  database. Stored RFC 3339 model timestamps are converted to the core's
  canonical spelling at this boundary.
- `IronSession` implements the core `Session` over iron's session type. Its
  `regenerate` rotates the id and CSRF token and clears old values. The wrapper
  copies the bridge back into the caller's session after every mutation.
- `Auth::router()` mounts every core route and commits iron's session on the
  response. It uses the same core `Auth::handle` as the Axum adapter.
- `Auth` keeps its constructors, accessors and method groups, so
  `Application::install_auth`, `ctx.current_user` and an application's calls do
  not change. `AUTH_CRATES.md` lists the surface below.
- The dispatcher only loads the user to resume a remember cookie. Without that
  cookie, a public request that never asks for the user performs no auth read.
  `Context::current_user` caches its answer for the rest of the request, and
  `session_mut()` clears the cache because the session may have changed.

API tokens now carry optional scopes. An empty list is an unrestricted legacy
token; a scoped token must contain the exact scope a caller requires. Rotation
issues a replacement with the old name and scopes and keeps the old token valid
for an explicit overlap. The memory and iron stores perform the replacement in
one operation. The schema column is nullable, so an existing table upgrades in
place.

The passkey crate's tests cover configuration validation, single-use and
expiring ceremony state, the last-factor guard and the step-up guard. They do
not run a browser or a hardware authenticator; a real registration and
authentication need an end-to-end browser test before the UI is called
shipped.

The 45 old tests are unchanged and pass through the new service.
`crates/iron/tests/auth_iron_store.rs` is the store contract suite, including a
SQLite rollback check. `crates/iron/tests/auth_http_parity.rs` sends the same
HTML and JSON flows to the Axum adapter and the iron adapter and compares
statuses, redirects, JSON, cookies, remember `Max-Age`, the four security
headers, HEAD bodies, anonymous page checks, remember-cookie resume, the
404/405 answers and the 64 KiB body cap.

## The semantic plane

Framework-agnostic does not mean one universal request or response type. The
core exposes typed decisions, and each adapter keeps its native extractor,
guard or middleware:

```rust
pub enum Decision {
    Allow(Principal),
    Deny(Challenge),
    StepUp(Challenge),
}
```

`Principal` carries the subject, tenant, authentication methods, authentication
time, expiry, scopes and assurance level. `Challenge` carries a protocol-aware
kind, a realm, a safe message and the required scope. `Authenticator` turns a
session or bearer credential into a `Decision`; `Authorizer` checks a principal
after extraction. An adapter maps a challenge to its own rejection type.
`iron-auth-http` maps the kinds to HTTP statuses and RFC 6750 challenge headers.
This is why the Axum, Actix, Poem and Rocket adapters share policy without
sharing a body type.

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
    // Default: two calls. A database store should override with one join.
    async fn find_user_with_totp(&self, id: i64)
        -> Result<Option<(AuthUser, Option<Totp>)>, StoreError>;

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

    // API tokens
    async fn insert_api_token(&self, token: ApiToken)
        -> Result<ApiToken, StoreError>;
    async fn find_api_token(&self, digest: &str)
        -> Result<Option<ApiToken>, StoreError>;
    async fn touch_api_token(&self, id: i64, used_at: &str)
        -> Result<(), StoreError>;
    async fn delete_api_token(&self, user_id: i64, id: i64)
        -> Result<bool, StoreError>;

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
  and API tokens, in one transaction.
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
pub trait Session: Send + Sync {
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
| `auth.methods` | Comma-separated names of the methods that authenticated this session |
| `auth.totp_user_id` | Pending second-factor user id |
| `auth.totp_version` | Version captured at the challenge |
| `auth.totp_started` | Challenge start time |
| `auth.totp_remember` | Whether remember-me was requested |
| `auth.totp_method` | Method that started the challenge, before the second factor |
| `auth.totp_ip` | Bound client address |
| `auth.totp_attempts` | Bad codes so far |
| `auth.csrf` | CSRF token, in the axum adapter |

### `Auth`

The core service holds only the store trait object, policy and a throttle map; it has no concrete database or host session store. Password hashing and verification run through `tokio::task::spawn_blocking`, because each Argon2 call is measured in tens of milliseconds and must not hold an async worker. A semaphore caps concurrent password tasks at eight, so a login burst also cannot start hundreds of 19 MiB hashes. The core needs a tokio runtime; every planned host provides one.

```rust
pub struct Auth { /* Arc<Inner> */ }

impl Auth {
    pub fn new(store: Arc<dyn AuthStore>, config: AuthConfig,
        cookies: CookieConfig) -> AuthResult<Auth>;

    pub fn config(&self) -> &AuthConfig;
    pub fn cookies(&self) -> &CookieConfig;
    pub fn remember_cookie_name(&self) -> &str;
    pub fn with_clock<F>(self, clock: F) -> Auth
    where F: Fn() -> i64 + Send + Sync + 'static;

    // The Phase 1 public service surface.
    pub async fn register(&self, email: &str, password: &str,
        confirmation: &str) -> AuthResult<PublicUser>;
    pub async fn sign_in(&self, email: &str, password: &str, remember: bool,
        ip: Option<&str>, session: &mut dyn Session) -> AuthResult<SignIn>;
    pub async fn current_user(&self, session: &dyn Session)
        -> AuthResult<Option<PublicUser>>;
    pub async fn resume(&self, raw: &str, session: &mut dyn Session)
        -> AuthResult<Option<Resumed>>;
    pub async fn sign_out(
        &self, user: Option<&PublicUser>, session: &mut dyn Session,
    ) -> AuthResult<()>;
    // Reset, confirmation, magic, TOTP and account edits follow the same shape.

    // One HTTP state machine for every adapter.
    pub async fn handle(&self, request: RequestData, session: &mut dyn Session)
        -> Reply;
}
```

`Auth::handle` owns the route table, CSRF check, page rendering, JSON shaping
and security headers. It does not read a socket, a cookie or a header. The
adapter reads the request and calls `RequestData::parse_with_client_ip`, the
shared parser, before it passes the neutral value to `handle`. The adapter
passes the socket peer, or a forwarded address only when the host trusts its
proxy.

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

// One shared parser for every adapter.
impl RequestData {
    pub fn parse(
        parts: &http::request::Parts,
        body: &[u8],
        path_prefix: &str,
        remember_cookie: &str,
    ) -> Result<Self, http::StatusCode>;
}

pub const MAX_REQUEST_BODY: usize = 64 * 1024;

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

`AuthConfig` lives in the core. The optional `google` field exists behind the
`oauth` feature. The session cookie name is a separate argument, so apps that
build `AuthConfig` with a literal do not break:

```rust
pub struct CookieConfig {
    pub session_name: String,
}
```

`Auth::remember_cookie_name()` is `{cookies.session_name}_remember`, built once
when the service is created, and returns `&str`. The return type changed from
`String` on 13 December 2026; a caller that needs an owned value calls
`.to_string()`. The iron adapter sets `session_name` from
`SessionStore::cookie_name()`. An Axum app
sets it to the same name it passes to `SessionManagerLayer`. If the two names
differ, the remember cookie is written under the wrong name. This is one
invariant, documented in the Axum example.

`AuthError` uses `http::StatusCode`, not `iron::http::Status`. It keeps
`message`, `fields` and `internal_detail`. The iron adapter wraps it and exposes
`status() -> iron::http::Status`.

### Memory implementations

`iron-auth-core` ships `MemoryStore` and `MemorySession` for tests and demos.
They use a mutex over `BTreeMap` data, assign user ids, and implement every
atomic method under one lock. They are not for production, because they do not
survive a restart and do not share state between processes.

### The core service

`Auth` is the adapter-facing service. It owns the rules and calls only the
`AuthStore`, `Session`, `Mailer` and `GoogleApi` traits. It implements the full
behaviour set: registration, password and Google sign-in, sign-out, current-user
reads, remember-me resume, password reset, confirmation, unlock, magic links,
TOTP, account editing and the HTTP state machine.

```rust
pub struct Auth { /* Arc<Inner> */ }

impl Auth {
    pub fn new(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
    ) -> AuthResult<Auth>;

    pub async fn handle(&self, request: RequestData, session: &mut dyn Session)
        -> Reply;

    pub async fn register(&self, email: &str, password: &str, confirmation: &str)
        -> AuthResult<PublicUser>;
    pub async fn sign_in(
        &self, email: &str, password: &str, remember: bool,
        ip: Option<&str>, session: &mut dyn Session,
    ) -> AuthResult<SignIn>;
    pub async fn current_user(&self, session: &dyn Session)
        -> AuthResult<Option<PublicUser>>;
    pub async fn resume(&self, raw: &str, session: &mut dyn Session)
        -> AuthResult<Option<Resumed>>;
    pub async fn sign_out(
        &self, user: Option<&PublicUser>, session: &mut dyn Session,
    ) -> AuthResult<()>;

    pub async fn issue_api_token(
        &self, user_id: i64, name: &str, ttl: Duration,
    ) -> AuthResult<IssuedApiToken>;
    pub async fn revoke_api_token(&self, user_id: i64, token_id: i64)
        -> AuthResult<bool>;
    pub async fn authenticate_api_token(&self, raw: &str)
        -> AuthResult<Option<PublicUser>>;

    pub fn config(&self) -> &AuthConfig;
    pub fn cookies(&self) -> &CookieConfig;
    pub fn remember_cookie_name(&self) -> &str;
}
```

`RequestGuard::user(&auth, &headers)` reads `Authorization: Bearer …` and
returns the same `PublicUser` or `None`. `IssuedApiToken.raw` is the only copy of
the bearer value; the row stores its SHA-256 digest.

`AuthError` uses `http::StatusCode`, keeps a client-safe message and field
errors, and exposes `internal_detail()` for logs only. `SignIn` carries the
public user, the raw remember token and a `totp_required` flag. A pending TOTP
challenge must be completed with `sign_in_totp` before the session is trusted.

Auth timestamps use `YYYY-MM-DD HH:MM:SS` in UTC, the same spelling as iron's
`UtcTime::to_db`. The parser also accepts RFC 3339 and legacy Unix-second rows.
`crates/iron/tests/auth_timestamp_parity.rs` is the cross-crate fixture.
Confirmation is a normal policy: with `confirmable = true`, registration sends
a confirmation mail and blocks sign-in until the link is used. The core ships a
`NoopMailer` default; a host that enables mail flows injects a real `Mailer`
with `Auth::new_with_mailer`.

`handle` is the route state machine. It parses the neutral `RequestData`, calls
the service methods, and returns a `Reply`. It does not know which framework
sent the request. Below the configured prefix it serves `/`, `/login`,
`/register`, `/logout`, `/session`, `/account`, `/password/forgot`,
`/password/reset`, `/confirmation`, `/confirmation/resend`, `/unlock`,
`/magic`, `/totp`, `/totp/recovery`, `/oauth/google/start` and
`/oauth/google/callback`.

## `iron-auth-axum`

The preview adapter is thin. It reads the `axum::Request`, calls
`RequestData::parse`, loads the `tower-sessions` session, calls `Auth::handle`,
and writes the `Reply`.

```rust
pub fn router(auth: Auth) -> axum::Router;

pub async fn current_user(
    auth: &Auth,
    session: &tower_sessions::Session,
) -> Result<Option<PublicUser>, AuthError>;
```

`current_user` is a convenience for application routes. There is no
`CurrentUser` extractor in the preview yet; the helper proves the same state can
be read without a second auth model.

The host adds the session layer. The router needs a `tower_sessions::Session`
in the request extensions.

```rust
use std::sync::Arc;

use axum::Router;
use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
use iron_auth_axum::router;
use tower_sessions::{MemoryStore as SessionStore, SessionManagerLayer};

let auth = Auth::new(
    Arc::new(MemoryStore::new()),
    AuthConfig::default(),
    CookieConfig { session_name: "_app_session".to_string() },
)?;
let sessions = SessionManagerLayer::new(SessionStore::default())
    .with_name("_app_session")
    .with_secure(false);

let app = Router::new()
    .merge(router(auth))
    .layer(sessions);
```

Rules:

- `CookieConfig::session_name` and the `SessionManagerLayer` name must match.
  The remember cookie is derived from the session cookie name.
- The router never creates a session layer. The host owns the store, the cookie
  flags and the expiry.
- A missing session layer is an extractor rejection; it is never a silent
  anonymous session.
- The body cap is 64 KiB. A larger body is `413`.
- The adapter reads `X-Forwarded-For` or `X-Real-IP` only when
  `trust_proxy_headers` is on, for the sign-in IP record. Enable it only behind
  a proxy that overwrites those headers; a direct client can spoof them.
- The preview uses `MemoryStore` for users and `tower_sessions::MemoryStore` for
  sessions. Neither survives a restart.

The adapter exposes every core route below the configured prefix, including
password reset, confirmation, unlock, magic links, TOTP and Google. The demo
configures no mailer and no Google provider; a host that wants delivery or
Google injects `new_with_mailer` or `new_with_google`.

`axum-login` is not a dependency. The auth layer has its own lockout,
session-version and CSRF rules. A later feature can add an optional
`axum-login` bridge.

## `iron-auth-actix`

The Actix adapter is the second full host. It does not reuse Axum's body or
rejection types. `scope(auth)` mounts every core route below
`AuthConfig::path_prefix`; the handler maps the Actix request to `RequestData`,
bridges the host `actix-session` session to the core `Session` trait, calls
`Auth::handle` and renders the neutral `Reply` through `iron-auth-http`.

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

Rules:

- `CookieConfig::session_name` and the `actix-session` cookie name must match.
  The host owns the store, key and cookie flags.
- The adapter snapshots `actix-session` entries into a `Send + Sync` session
  bridge and commits only changed keys, so non-auth application data survives.
- A missing session middleware is never a silent sign-in: no cookie is written
  and state-changing POSTs fail CSRF.
- Statuses, redirects, HTML, JSON, cookies, CSRF, security headers, `HEAD` and
  the 64 KiB `413` cap match the Axum adapter in parity tests.
- The native bearer seam stays: `ActixAuth`, `Authenticated` (`FromRequest`),
  `principal_middleware` (`Next`) and `AuthFailure` (`ResponseError` with
  `WWW-Authenticate`). `ActixAuth::authorize(&principal, scope)` is the separate
  scope check. A missing or invalid token is a native `401`; a missing scope is
  the challenge's `403`; an unavailable store is `503`.
- `CurrentUser` and `current_user(&auth, &session)` read the current user for
  application routes. `examples/auth-actix` is the runnable demo.

## `iron-auth-poem`

The Poem adapter is the third full host. `route(auth)` returns a `poem::Route`
that already carries every core route below `AuthConfig::path_prefix`. The
handler maps the Poem request to core `RequestData`, bridges Poem's
`poem::session::ServerSession` to the core `Session` trait, calls
`Auth::handle` and renders the neutral `Reply` through `iron-auth-http`.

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

Rules:

- Add host routes directly to the `Route` returned by `route(auth)`. Do not
  wrap it together with a `/` route in `.nest("/", ...)`: Poem's root nest
  catch-all shadows the root route.
- `CookieConfig::session_name` and the `ServerSession` cookie name must match.
  The host owns the storage and cookie flags. Poem 3.1.12 includes its session
  layer behind the `session` feature; there is no separate `poem-session`
  crate.
- The adapter snapshots `session.entries()` into a `BTreeMap` and commits only
  changed or removed keys (`set`/`remove`), calls `session.renew()` on sign-in
  and `session.purge()` on sign-out, so non-auth application data survives.
- A missing `ServerSession` middleware is never a silent sign-in: no cookie is
  written and state-changing POSTs fail CSRF.
- Statuses, redirects, HTML, JSON, cookies, CSRF, security headers, `HEAD` and
  the 64 KiB `413` cap match the Axum adapter in parity tests.
- The bearer seam is native: `Authenticated` (`FromRequest`), `AuthFailure`
  (`ResponseError` with `WWW-Authenticate`), and the separate
  `Auth::authenticate` / `Auth::authorize` scope check. A missing or invalid
  token is `401`; a missing scope is the challenge's `403`; an unavailable store
  is `503`.
- `CurrentUser` and `current_user(&auth, &session)` read the current user for
  application routes. `examples/auth-poem` is the runnable demo.

## `iron-auth-rocket`

The Rocket adapter is the fourth full host. `routes(auth)` (with a `route(auth)`
alias) returns `Vec<rocket::Route>` carrying every core route below
`AuthConfig::path_prefix`; mount it at `/`. Host routes mount separately with
`rocket::routes![...]`. A handler maps the Rocket request to core `RequestData`,
bridges the adapter session to the core `Session` trait, calls `Auth::handle`
and renders the neutral `Reply` through `iron-auth-http`.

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

Rules:

- Rocket 0.5 has no official server-side session crate. The adapter ships the
  `SessionStore` trait, `MemorySessionStore`, managed `RocketSessions` and a
  `Fairing`; the session id lives in a Rocket private cookie named
  `CookieConfig::session_name` (enable Rocket's `secrets` feature), and the
  session data lives in the store. The cookie is `HttpOnly`, `SameSite=Lax`,
  `Path=/`, and Rocket adds `Secure` when TLS is configured. A host can share
  sessions by implementing `SessionStore` and using
  `RocketSessions::new`/`from_arc`; `session_get` and `session_set` read
  and write application keys.
- The bridge snapshots session entries into a `BTreeMap` and commits only
  changed or removed keys, so non-auth application data survives. Sign-in
  regenerates the session id and CSRF token; sign-out destroys the entry.
- A missing `Fairing` is never a silent sign-in: no cookie is written and
  state-changing POSTs fail CSRF.
- The body is read from `rocket::data::Data` with `open(MAX_REQUEST_BODY)` and
  the same 64 KiB `413` cap as the other adapters.
- Statuses, redirects, HTML, JSON, cookies, CSRF, security headers and `HEAD`
  (Rocket strips the body after routing; the adapter sets the same
  `Content-Length` and `Content-Type`) match the Axum adapter in parity tests.
- The bearer seam is native: `Authenticated` (`FromRequest`),
  `AuthFailure` (`Responder` with `WWW-Authenticate`), and the separate
  `Auth::authenticate` / `Auth::authorize` scope check. A missing or invalid
  token is `401`; a missing scope is the challenge's `403`; an unavailable
  store is `503`.
- `CurrentUser` (a `FromRequest` guard) and
  `current_user(&auth, &jar, sessions)` read the current user for application
  routes. `examples/auth-rocket` is the runnable demo. Tests use Rocket's
  async local `Client`: 10 browser tests, 2 Axum/Rocket parity tests, 4 unit
  tests and 2 doc tests pass.

## `iron-auth-sqlx`

Status: in the tree (`f4fc0724`, 2026-12-25); SQLx 0.9.1, Rust 1.94.

The SQLx crate gives the Axum path a real SQL store:

```rust
pub struct SqliteStore { /* sqlx::SqlitePool */ }
pub struct PostgresStore { /* sqlx::PgPool */ }
pub struct MySqlStore { /* sqlx::MySqlPool */ }

impl SqliteStore {
    pub fn new(pool: sqlx::SqlitePool) -> Self;
    pub fn pool(&self) -> &sqlx::SqlitePool;
}
```

The `sqlite` (default), `postgres` and `mysql` features select the compiled
backends; `sqlite`, `postgres` and `mysql` modules hold each store and its
`MIGRATOR`, and the crate root re-exports `SqliteStore`, `PostgresStore` and
`MySqlStore`. Each type implements `AuthStore`. Each backend ships its own SQL
because placeholders, upserts and `RETURNING` differ:

| Backend | `consume_token` | `replace_tokens` |
|---|---|---|
| SQLite | `DELETE ... RETURNING` | transaction |
| PostgreSQL | `DELETE ... RETURNING` | transaction |
| MySQL | `SELECT ... FOR UPDATE` + `DELETE` in a transaction | transaction |

The follow-up adds `claim_totp_step` to each backend. It uses a conditional
`UPDATE ... WHERE last_used_step IS NULL OR last_used_step < ?` and returns the
number of changed rows. One winner, no read-then-write window.

Migrations are SQL files per backend:

```text
migrations/sqlite/0001_auth.sql
migrations/sqlite/0002_totp_step.sql
migrations/postgres/0001_auth.sql
migrations/postgres/0002_totp_step.sql
migrations/mysql/0001_auth.sql
migrations/mysql/0002_totp_step.sql
```

The app runs them, not the library:

```rust
iron_auth_sqlx::sqlite::MIGRATOR.run(&pool).await?;
```

`MIGRATOR` is a `sqlx::migrate::Migrator` built with `sqlx::migrate!` at compile
time. The app can also copy the SQL into its own migrator. The crate never runs
a migration on construction. The `mysql` feature also enables `sqlx/mysql-rsa`
so MySQL 8 accounts authenticate without TLS. The workspace patches
`sqlx-sqlite` 0.9.1 locally (`crates/iron-auth-sqlx/vendor/sqlx-sqlite`) only to
accept `libsqlite3-sys` 0.41.0, the version `rusqlite` 0.44 requires for the
RustSec fix; Cargo allows one `links = "sqlite3"` package. Tests on Windows
2026-12-25: SQLite store 14 (12 contract + 2 rollback-trigger tests), schema
parity 2 (three SQL sets and the live SQLite catalogue), time helper 1, doc test
ignored; PostgreSQL and MySQL contract suites compile and skip without
`IRON_AUTH_SQLX_POSTGRES_URL` / `IRON_AUTH_SQLX_MYSQL_URL`; the `auth-sqlx` CI
job runs them against PostgreSQL 16 and MySQL 8.0 services.

## `iron` adapter

The current public surface stays. The 45 tests and the demo are the behaviour
gate; `crates/iron-auth-api-fixture` is the signature gate and is in the tree.
It binds the return type of every method group, including `resume`'s
`Option<Resumed>`. An in-crate test can pass after a signature change, so the
fixture is not optional.

The module keeps these public exports:

| Export | Notes |
|---|---|
| `Auth`, `AuthResult`, `SignIn`, `Resumed` | Service and return types; `Resumed` carries the replacement remember token |
| `AuthConfig`, `TotpConfig` | Policy |
| `AuthError` | Wrapped core error |
| `PublicUser` | JSON-safe user |
| `ApiToken`, `IssuedApiToken`, `RequestGuard`, `bearer_token` | Hashed API tokens and the bearer guard |
| `Mailer`, `Email`, `MemoryMailer` | Mail interface |
| `router`, `migration`, `migrations` | Router and migrations |
| `totp_code` | Test and CLI helper |
| `IronStore` | Store over iron's `Database`; an advanced host seam |
| `AuditSink`, `AuthAuditEvent`, `AuditResult`, `AuditError` | Event contract |
| `IronAuditSink`, `MemoryAuditSink`, `NoopAuditSink` | Durable, memory and discard sinks |
| `GoogleApi`, `GoogleOAuth`, `GoogleProfile` | With `oauth` |

| Group | Methods |
|---|---|
| Constructors | `new`, `new_with_mailer`, `new_with_google`, `new_with_mailer_and_audit`, `new_with_google_and_audit` (`oauth`) |
| Reads | `config`, `database`, `sessions`, `remember_cookie_name` |
| Registration | `register` |
| Sign-in and out | `sign_in`, `current_user`, `resume`, `revoke_remember_token`, `sign_out` |
| Recovery | `request_password_reset`, `reset_password` |
| Confirmation | `confirm`, `resend_confirmation` |
| Unlock | `request_unlock`, `unlock` |
| Magic links | `request_magic_link`, `magic_sign_in` |
| TOTP | `sign_in_totp`, `begin_totp`, `confirm_totp`, `disable_totp`, `regenerate_totp_recovery_codes` |
| Account | `change_email`, `change_password`, `disconnect_google` |
| API tokens | `issue_api_token`, `revoke_api_token`, `authenticate_api_token` |
| Google | `google_authorize_url`, `google_sign_in`, `google_callback` |
| Router and migrations | `router`, `migration`, `migrations` |

The 45 tests cover the main groups. The external fixture type-checks the
service methods, constructors, migrations, errors and application install
calls, including the `oauth` feature, from a crate outside `iron`:

```bash
cargo test -p iron-auth-api-fixture
cargo test -p iron-auth-api-fixture --features oauth
```

### Frozen surface and how to roll back

The freeze is a signature gate, not a promise that nothing can change.

Frozen in 1.x:

- The `AuthStore`, `Session`, `Mailer` and `AuditSink` traits, including the
  one-use methods `consume_token` and `consume_totp_step`.
- The `iron` exports in the table above and their signatures. The external
  fixture `crates/iron-auth-api-fixture/tests/api.rs` fails on a breaking
  change.
- The public messages in `crates/iron-auth-core/src/error.rs`: the generic
  credential error, the generic link error, the throttle error, the CSRF error
  and the internal error. A client may match on the status and the message.
- The route table in [the manual](AUTH.md#routes) and the five migrations
  listed under [Iron migrations](#iron-migrations) below.

Schema, in order: `users`, `auth_tokens`, `auth_api_tokens`, `auth_totp`,
`audit_events`. The unique indexes are `users.email`, `users.oauth_subject`,
`auth_tokens.digest`, `auth_api_tokens.digest` and `auth_totp.user_id`.

Changes: within 1.x, additive only. A new column is a new forward migration, a
row in the schema table and a passing `crates/iron/tests/auth_migrations.rs`
and `crates/iron/tests/auth_schema_parity.rs`. A removed or renamed column, a
changed trait method or a changed public message needs 2.0.

Rollback: every auth migration is forward-only by design
(`a_rollback_refuses_a_forward_only_auth_migration` in
`crates/iron/tests/auth_migrations.rs`). There is no `down`. To go back,
restore the database backup taken before the upgrade and run the matching
binary. A bad migration is corrected by a new forward migration, never by a
reverse one. A schema change needs the maintainer who owns the schema and one
reviewer, and it must update both ports' tests when the contract changes.

### Audit events

The core defines `AuditSink`, `AuthAuditEvent`, `AuditResult` and `AuditError`.
`NoopAuditSink` is the core default; `MemoryAuditSink` records events for tests.
The iron adapter's `Auth::new`, `new_with_mailer` and `new_with_google` install
`IronAuditSink`, which writes the `audit_events` table. Pass a custom sink with
`new_with_mailer_and_audit`, or `new_with_google_and_audit` with `oauth`.

The event names and safe metadata keys are in [the manual](AUTH.md#audit-events).
The record carries the account, result, IP, optional metadata and time; it
never carries a password, a raw token or a session id. Delivery is best effort.

`AuditQuery` reads the same events back. `AuditFilter` selects a required
account, action, result and an inclusive time range; `AuditCounters` holds the
success, failure, lockout and reset totals for a filter. `MemoryAuditSink`
and `IronAuditSink` both implement it. `IronAuditSink::counters` runs four
count queries (success, failure, lockout, reset); `events` applies
`LIMIT`/`OFFSET`. The counters are for
operators and tests, not for a security guarantee: a best-effort sink can miss
an event, and the table has no append-only protection.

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
    inner: Arc<Inner>,
}

struct Inner {
    db: Database,
    sessions: Arc<SessionStore>,
    config: AuthConfig,
    core: iron_auth_core::Auth,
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

`IronSession` implements the core `Session` trait over an owned iron `Session`
that the wrapper clones. `current_user` uses the read form; every mutating
method copies the bridge back into the caller's session. The methods are
boilerplate, not policy.

`Auth::router()` keeps its return type. The handler:

1. loads iron's `Session` from `SessionStore` using the request cookie;
2. calls `RequestData::parse_with_client_ip` for the query, form or JSON body,
   CSRF value, remember cookie, trusted client address and path prefix;
3. calls `core.handle`;
4. commits the session to the response;
5. writes the `Reply` headers, cookies and body.

The core `handle` loads the current user, resumes a remember cookie, clears a
stale session, and clears an invalid remember cookie. The adapter only loads the
session and calls the shared parser; it does not decide who is signed in.

That glue is small. The route table and pages are in the core. The old
duplicated router and service are deleted. The free function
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
`migration()` returns the first; `migrations()` returns all five below. The
free functions `iron::auth::migration()` and `iron::auth::migrations()` stay
too.

### Iron migrations

The iron layer converts the core schema into `orm::Migration` values:

| Migration | Tables |
|---|---|
| `20261208000001 create_auth` | `users`, `auth_tokens` |
| `20261210000001 create_auth_totp` | `auth_totp` |
| `20261212000001 create_auth_api_tokens` | `auth_api_tokens` |
| `20261213000001 create_auth_audit_events` | `audit_events` |
| `20261214000001 add_auth_totp_last_used_step` | `auth_totp.last_used_step` |

`Application::migrate()` runs them. The app still runs the migrations; install
does not. `install_auth` registers all five.

## Migration ownership

| Artifact | Owner | Format | Who runs it |
|---|---|---|---|
| Schema contract | `iron-auth-core` | Rust data (`Table`, `Column`, `Index`) | Nobody |
| `users`, `auth_tokens`, `auth_api_tokens`, `auth_totp` | `iron` auth module | `orm::Migration` | `Application::migrate()` |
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
pub const SCHEMA: &[Table] = &[ /* users, auth_tokens, auth_api_tokens, auth_totp, audit_events */ ];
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
3. **`auth_tokens`, `auth_api_tokens` and `auth_totp` are auth-owned.** The app
   must not edit them. Every new column is additive and versioned.
4. **`users` is the auth user table.** The app may add columns. The auth columns
   are required. An app with a different user table implements `AuthStore` for
   it; the built-in stores do not guess.
5. **The schema is one contract.** `crates/iron/tests/auth_schema_parity.rs`
   compares the core schema with the iron migrations today: table, column,
   type, nullability, primary key and index names. The SQLx migrations are
   compared in `crates/iron-auth-sqlx/tests/schema_parity.rs` against `SCHEMA`
   (all three SQL sets, plus the live SQLite catalogue after `MIGRATOR.run`).
   Drift fails the build.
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
| `auth_api_tokens` | `id`, `user_id`, `name`, `digest`, `scopes`, `expires_at`, `last_used_at`, `created_at`, `updated_at` | Unique `digest`; index `(user_id)` |
| `auth_totp` | `id`, `user_id`, `secret`, `enabled_at`, `created_at`, `updated_at` | Unique `user_id` |
| `audit_events` | `id`, `user_id`, `action`, `result`, `ip`, `user_agent`, `metadata`, `created_at`, `updated_at` | Index `(user_id, created_at)`; index `(action, created_at)`; index `(created_at)` |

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

The follow-up adds a later iron migration and `0002_totp_step.sql` for SQLx.
`install_auth` would then register all five. The 45 tests run before and after.
This is a security fix, not a new feature, and it does not block the refactor.

## Test matrix

The 45 current auth tests stay as the behaviour gate. Their cases and
assertions do not change. A few setup helpers may read through the store instead
of the ORM model. They drive the real iron router with cookies; they are the
compatibility proof. New suites cover the core and the other adapters.

| Suite | Runs against | What it proves |
|---|---|---|
| Core unit | No I/O | Password rules, email normalization, token digests, TOTP RFC vector, config checks, page HTML |
| Core service | `MemoryStore` + `MemorySession` | The same 45 behaviours with no iron, database or axum |
| Store contract | `MemoryStore`, `IronStore` on memory, a SQLite rollback check | Atomic consume, replace, rollback on a failed compound write, schema agreement; the five-backend matrix is Phase 2 |
| HTTP parity | iron router and axum router | Same routes, statuses, cookies, JSON, CSRF, headers and body cap |
| Iron adapter | `Application` + iron `Database` + `SessionStore` | `install_auth`, `ctx.current_user`, `Auth::new(db, sessions, config)`, migrations |
| Axum adapter | `tower-sessions` memory store | Session layer, missing layer, cookie flags, `current_user` helper |
| SQLx adapter | SQLite, PostgreSQL, MySQL | Migrations, unique email, concurrent consume |
| Security regressions | Both adapters and every store | TOTP replay (follow-up), concurrent recovery code, session fixation, CSRF, enumeration, token replace |
| Public API fixture | A crate outside `iron` | Uses `iron::auth` as an external user, destructures `Auth::migrations()`, builds an exhaustive `AuthConfig`, type-checks each method group |
| Build matrix | Every feature combination | Core has no axum, iron or SQL; iron works without SQL drivers |

The public API fixture is the signature gate. The 45 in-crate tests cannot catch
a public type or array-length change. The iron store contract runs against
memory and a SQLite rollback check today; the five-backend matrix is Phase 2.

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
    same-origin` and `X-Frame-Options: DENY`. The host owns the CSP.
16. A body over 64 KiB returns `413`.
17. `HEAD` returns headers and no body.
18. An unknown path returns `404`; a wrong method returns `405`.
19. The session cookie is `HttpOnly`; the host sets `SameSite` and `Secure`.
20. The remember cookie is set, rotated on resume and cleared at the right
    times. A reused old token does not resume.
21. Google start redirects with `state` and PKCE; the callback signs in; a bad
    `state` is rejected.
22. A recovery code signs in once and cannot be reused.
23. A JSON request with `X-CSRF-Token` succeeds; without it, `403`.
24. A remembered browser resumes after the session expires.
25. A timed-out session is rejected on the next request.

The assertions come from one shared case table. The iron case uses
`Application::call`; the axum case uses `tower::ServiceExt::oneshot`. Both see
the real router, not a mock of it.

### Target feature matrix

The commands for crates and features marked planned do not exist in the preview.

```bash
cargo test -p iron-auth-core
cargo bench -p iron-auth-core --bench auth   # sign-in, session, API token
cargo test -p iron-auth-axum
cargo test -p iron-auth-sqlx --features sqlite
cargo test -p iron-auth-sqlx --features postgres   # CI service
cargo test -p iron-auth-sqlx --features mysql      # CI service
cargo test -p iron-framework --no-default-features --features auth
cargo test -p iron-framework --features auth,oauth
cargo test --workspace
cargo tree -p iron-auth-core   # no axum, iron, sqlx or tower-sessions
```

Also:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo doc --workspace --no-deps` with `RUSTDOCFLAGS="-D warnings"`
- the MSRV check at `1.89` for the core/adapter crates (`iron-auth-sqlx`
  requires Rust 1.94 for SQLx 0.9.1)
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
- Keep auth routes in the live `RouteTable`: a route-table or full-plugin
  generation swap replaces the table in the built router without rebuilding
  axum, and the old table drops when its last request ends (`591f998b`).
- Route data (`routes.iron`, `Application::apply_routes_data`) builds the same
  live `RouteTable` as the compiled DSL. Auth and host routes swap into the
  built router without compiling, and a bad file keeps the old table serving
  (`3073d93d`).
- Keep the two existing migrations in the refactor. The TOTP step migration is
  a separate follow-up.
- Keep the Go contract untouched. This split is Rust-only.

## Non-goals

- Passkey ceremony routes and pages inside the existing adapters; the separate
  `iron-auth-passkey` crate provides the ceremony and storage layer.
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
4. **SQLx (done, `f4fc0724`).** Added the three stores, the SQL migrations and
   the store contract tests.
5. **Iron adapter (1–1.5 weeks).** Swap `Auth` onto the core, add the error and
   mail adapters and the router glue, and keep the 45 tests green.
6. **Follow-up: TOTP step (0.5 week, after the refactor).** Add the column, the
   claim method, the fifth migration, `all_migrations()` and the replay tests.
   This is not part of the compatibility gate.

The slowest parts are the store contract and the HTTP parity harness, not the
router. The pages, messages and rules already exist; the work is moving them
behind interfaces without changing what a user sees.

## Decisions taken

1. The iron layer is a module in the `iron` crate, not a separate crate. A
   crate would create a dependency cycle.
2. The core owns the rules and the schema contract. Each adapter owns the
   migration format and the runner.
3. `users` remains the auth user table. The app may add columns; another table
   needs a custom `AuthStore`.
4. The refactor keeps every current feature and the current schema. TOTP replay
   protection is a separate follow-up with a fifth migration.
5. The 45 current tests are the behaviour gate. They are not replaced by
   core tests; both run.
6. No adapter runs a migration on construction. The app always runs it.
