# Axum auth: the Phase 1 preview

Status: **Phase 1 complete; preview until release**. The neutral `Auth`
service, the `iron-auth-axum` adapter and the `auth-axum` demo are in the tree.
This is the first runnable multi-framework host. It is not a release.

The preview covers:

- registration with Argon2id password hashing;
- password sign-in and sign-out;
- server-side sessions with rotation;
- remember-me cookies;
- CSRF checks on every state-changing POST;
- the JSON session endpoint;
- a signed-in account page.

The adapter also routes password reset, confirmation, unlock, magic links, TOTP,
account editing and Google. The demo injects no mailer and no Google provider,
so it shows those pages without sending mail or contacting Google. It
does **not** cover SQL stores; the Actix, Poem and Rocket browser-route
adapters live in `iron-auth-actix`, `iron-auth-poem` and `iron-auth-rocket`.
The iron adapter over
`IronStore` shares the same HTTP contract and now runs the full core behind
`iron::auth`; its 45 old tests pass unchanged. Those later phases are in
[the product map](AUTH_MULTI_FRAMEWORK.md).

## Run the demo

From the repository root:

```bash
cargo run -p auth-axum
```

The demo prints its local URL. Open `/` and follow these steps:

1. Select **Create an account**.
2. Register with an email and a password of at least 15 characters.
3. Sign in. The dashboard shows the account email.
4. Open the account page.
5. Sign out.

Data lives in process memory. Restarting the demo creates a fresh database and a
fresh session store. This is deliberate: it makes the first adapter easy to run
without Docker or a database.

## Use the adapter

```toml
[dependencies]
axum = "0.8"
iron-auth-core = { path = "../../crates/iron-auth-core" }
iron-auth-axum = { path = "../../crates/iron-auth-axum" }
tower-sessions = "0.15"
```

```rust
use std::sync::Arc;

use axum::Router;
use iron_auth_axum::router;
use iron_auth_core::{
    Auth, AuthConfig, CookieConfig, MemoryStore,
};
use tower_sessions::{MemoryStore as SessionStore, SessionManagerLayer};

let auth = Auth::new(
    Arc::new(MemoryStore::new()),
    AuthConfig::default(),
    CookieConfig {
        session_name: "_auth_session".to_string(),
    },
)?;

let sessions = SessionManagerLayer::new(SessionStore::default())
    .with_name("_auth_session")
    .with_secure(false);

let app = Router::new()
    .merge(router(auth))
    .layer(sessions);
```

`router(auth)` returns a router with the configured `/auth` prefix already
applied. Merge it at the root of the application. Do not nest it under `/auth` a
second time.

### The cookie name is one contract

`CookieConfig::session_name` and the `SessionManagerLayer` name must match. The
core derives the remember cookie as `{session_name}_remember`. If the two names
differ, the session works but the remember cookie is read and written under a
name the session layer does not use.

The demo uses `_auth_session` in both places.

### Read the current user

The adapter exposes a helper for ordinary application routes:

```rust
use axum::extract::State;
use axum::response::Html;
use iron_auth_core::Auth;
use iron_auth_axum::current_user;
use tower_sessions::Session;

async fn dashboard(
    State(auth): State<Auth>,
    session: Session,
) -> Html<String> {
    match current_user(&auth, &session).await {
        Ok(Some(user)) => Html(format!("<h1>{}</h1>", user.email)),
        Ok(None) => Html("<p>Not signed in.</p>".to_string()),
        Err(error) => Html(format!("<p>{}</p>", error.message())),
    }
}
```

The helper reads the same session keys as `Auth::handle`. It is a read, not a
second auth model. A route that needs `State<Auth>` must receive it from the
application router. The auth router already carries its own clone.

### Require a principal

The native extractor accepts a bearer token or the host session and returns a
typed principal:

```rust
use axum::routing::get;
use iron_auth_axum::Authenticated;

async fn me(user: Authenticated) -> String {
    format!("user {} with AAL {:?}", user.principal().subject, user.assurance())
}

let app = Router::new()
    .route("/api/me", get(me))
    .with_state(auth);
```

A missing credential is `401`, a bad token is `401` with a
`WWW-Authenticate: Bearer error="invalid_token"` header, and a required second
factor is `403`. The extractor inserts no state and owns no middleware; the
host keeps its Axum routing and `tower-sessions` layer.

## Routes

| Method | Path | Result |
|---|---|---|
| `GET` | `/auth` | `303` to the dashboard or the login page |
| `GET` | `/auth/login` | Sign-in HTML page |
| `POST` | `/auth/login` | Sign in with form or JSON |
| `GET` | `/auth/register` | Registration HTML page |
| `POST` | `/auth/register` | Create an account |
| `POST` | `/auth/logout` | Destroy the session and revoke remember tokens |
| `GET` | `/auth/session` | JSON `{user, csrf_token}` |
| `GET` | `/auth/account` | Signed-in account page |

Unknown paths are `404`. A known path with the wrong method is `405`.

### Forms, JSON and CSRF

The adapter accepts:

- `application/x-www-form-urlencoded`;
- a flat JSON object with the same field names.

HTML forms send the CSRF token in the `authenticity_token` field. A JSON client
may send the same value in that field or in the `X-CSRF-Token` header.

The adapter merges query-string fields with the form or JSON body. Query fields
come first; a body field with the same name wins. A token link such as
`GET /auth/password/reset?token=...` therefore reaches the reset page. The Axum
adapter test and the Axum/iron parity test both cover that reset token.

Fields:

| Route | Fields |
|---|---|
| Login | `email`, `password`, optional `remember_me` |
| Registration | `email`, `password`, `password_confirmation` |

A request body over 64 KiB is `413`. A missing or wrong CSRF token is `403`.
Missing or invalid credentials return the same message for an unknown email and
a wrong password, so the response cannot enumerate accounts.

The JSON session response is:

```json
{
  "user": {
    "id": 1,
    "email": "ada@example.com",
    "confirmed": true
  },
  "csrf_token": "…"
}
```

`user` is `null` when no one is signed in.

## Security behavior

- Passwords use Argon2id with a random salt.
- Argon2 hashing and verification run on tokio's blocking pool, at most eight
  at a time. A burst of sign-ins cannot occupy an async worker or start an
  unbounded set of hashing threads.
- A successful sign-in rotates the session id and the CSRF token.
- A session carries the user id, the session version and the sign-in time.
  Remember tokens carry the version too, so a version change also stops a
  remembered browser from resuming. A password change increments it.
- Five bad passwords lock the account for the configured unlock window.
- Login attempts are throttled before the lockout counter.
- Remember tokens are random and expiring, and are stored only as SHA-256
  digests. Sign-out, password change and lockout revoke them.
- The remember cookie is separate from the session cookie, so a host can revoke
  it without destroying the current session.
- Client IPs come from the socket peer. With `trust_proxy_headers` on, the
  adapter reads `X-Forwarded-For` or `X-Real-IP` instead. Enable it only behind
  a proxy that overwrites those headers; a direct client can spoof the IP.
- Responses set `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY` and `Referrer-Policy: same-origin`.

The demo uses `secure_cookies = false` because it runs on plain localhost. Set
`secure_cookies = true` and use HTTPS outside local development.

## What this does not do

- It does not persist users, tokens or sessions across a restart.
- It does not ship a SQL store; the separate `iron-auth-sqlx` crate provides
  SQLite, PostgreSQL and MySQL stores and their migrations.
- The demo sends no email. Reset, confirmation, unlock and magic-link routes
  exist and work when `Auth::new_with_mailer` gets a real `Mailer`; the demo
  uses the default discarding mailer.
- A resume rotates the remember token: the presented cookie is deleted, the
  reply carries the replacement, and a reused old cookie does not resume. They
  are version-bound, expiring, and revoked by sign-out, password change and
  lockout.
- TOTP is implemented and available on the account page. Google sign-in is
  implemented behind the `oauth` feature; the demo has no Google client.
- It provides a native `Authenticated` extractor for bearer tokens and
  `tower-sessions` sessions. Use `current_user(&auth, &session)` when you only
  want the account and not the full principal.
- The adapter API is a preview and may change before the first release.

## Test the preview

```bash
cargo test -p iron-auth-core
cargo test -p iron-auth-axum
cargo test -p iron-framework --features auth --test auth_iron_store
cargo test -p iron-framework --features auth --test auth_http_parity
cargo test -p iron-auth-api-fixture
cargo test -p iron-auth-api-fixture --features oauth
cargo check -p auth-axum
```

The core tests cover registration, sign-in, session versioning, lockout, CSRF,
remember-me and the HTTP state machine. The adapter tests cover the router,
session bridge, form, JSON and query parsing, and response mapping. Run
`cargo run -p auth-axum` for the browser check.

## Next

Phase 1 is complete: the core, the Axum adapter, the core-backed `iron::auth`
service, the Axum/iron HTTP parity harness and the external API fixture are in
the tree. The SQLx stores are now in `iron-auth-sqlx`; the remaining hosts
(Actix, Poem and Rocket) are in the tree too. See [AUTH_CRATES.md](AUTH_CRATES.md)
for the full crate map.
