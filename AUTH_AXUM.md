# Axum auth: the Phase 1 preview

Status: **Phase 1 preview**. The neutral `Auth` service, the
`iron-auth-axum` adapter and the `auth-axum` demo are in the tree. This is the
first runnable multi-framework host. It is not a release.

The preview covers:

- registration with Argon2id password hashing;
- password sign-in and sign-out;
- server-side sessions with rotation;
- remember-me cookies;
- CSRF checks on every state-changing POST;
- the JSON session endpoint;
- a signed-in account page.

It does **not** cover SQL stores, password-reset delivery, confirmation
delivery, magic links, TOTP, Google sign-in, the iron compatibility wrapper or
Actix-web, Poem and Rocket. Those are the next phases in
[the product map](AUTH_MULTI_FRAMEWORK.md).

## Run the demo

From the repository root:

```bash
cargo run -p auth-axum
```

The demo prints its local URL. Open `/` and follow these steps:

1. Select **Create an account**.
2. Register with an email and a password of at least 12 characters.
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
- A successful sign-in rotates the session id and the CSRF token.
- A session carries the user id, the session version and the sign-in time.
  Remember tokens carry the version too, so a version change also stops a
  remembered browser from resuming. Account editing will increment it when it
  lands.
- Five bad passwords lock the account for the configured unlock window.
- Login attempts are throttled before the lockout counter.
- Remember tokens are random and expiring, and are stored only as SHA-256
  digests. Sign-out revokes them. Password-change revocation lands with account
  editing.
- The remember cookie is separate from the session cookie, so a host can revoke
  it without destroying the current session.
- Client IPs come from `X-Forwarded-For` or `X-Real-IP` when the adapter sees
  them. Trust those headers only behind a proxy that overwrites them; a direct
  client can spoof the stored IP.
- Responses set `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY` and `Referrer-Policy: same-origin`.

The demo uses `secure_cookies = false` because it runs on plain localhost. Set
`secure_cookies = true` and use HTTPS outside local development.

## What this does not do

- It does not persist users, tokens or sessions across a restart.
- It does not ship a SQL store.
- It does not send email. Reset, confirmation, unlock and magic-link flows are
  not part of this preview. `confirmable = true` is rejected by `Auth::new`
  until confirmation delivery exists.
- Remember tokens are not rotated on resume yet. They are version-bound,
  expiring, and revoked by sign-out, password change and lockout.
- It does not implement TOTP or Google sign-in.
- It does not provide an app-route `CurrentUser` extractor yet. Use
  `current_user(&auth, &session)` for now.
- It does not migrate the iron module or the iron database.
- The adapter API is a preview and may change before the first release.

## Test the preview

```bash
cargo test -p iron-auth-core
cargo test -p iron-auth-axum
cargo check -p auth-axum
```

The core tests cover registration, sign-in, session versioning, lockout, CSRF,
remember-me and the HTTP state machine. The adapter tests cover the router,
session bridge, form/JSON parsing and response mapping. Run
`cargo run -p auth-axum` for the browser check.

## Next

The next Phase 1 work is the iron wrapper and the external API fixture. SQLx
stores and the remaining hosts stay in Phase 2 and Phase 3, as the map says.
