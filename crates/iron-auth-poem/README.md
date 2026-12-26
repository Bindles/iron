# iron-auth-poem

The Poem host for `iron-auth-core`.

It provides two native seams:

- `route(auth)` mounts every browser auth route below `AuthConfig::path_prefix`
  (HTML pages, forms, CSRF, cookies, TOTP, reset, confirmation, magic links and
  JSON replies). It bridges Poem's `ServerSession` session to the core
  `Session` trait and renders replies through `iron-auth-http`, so statuses,
  redirects, cookies, security headers, `HEAD` and the 64 KiB body cap match
  `iron-auth-axum` and `iron-auth-actix`.
- `CurrentUser`, `current_user(&auth, &session)`, `Authenticated` and
  `AuthFailure` cover application routes and the native bearer-token seam.

```toml
[dependencies]
iron-auth-poem = "1.0"
poem = { version = "3", features = ["server", "session"] }
```

```rust
use iron_auth_poem::{route, CurrentUser};
use poem::session::{CookieConfig, MemoryStorage, ServerSession};
use poem::web::cookie::SameSite;
use poem::{get, handler, EndpointExt};

let cookie = CookieConfig::new()
    .name("_auth_session")
    .secure(false)
    .same_site(Some(SameSite::Lax));

let app = route(auth.clone())
    .at("/dashboard", get(dashboard))
    .data(auth)
    .with(ServerSession::new(cookie, MemoryStorage::new()));
```

`route(auth)` returns a `poem::Route` that already contains the auth routes;
add host routes directly to it. Do not wrap it in `.nest("/", ...)` together
with a `/` route: Poem's root nest catch-all shadows the root route.

The `ServerSession` cookie name must match `CookieConfig::session_name`; the
core derives the remember cookie as `{session_name}_remember`. The host owns
the session storage, the cookie flags and the session lifetime. The adapter
snapshots the session for the core call and commits only changed keys, so
non-auth application session data survives.

The route needs the `ServerSession` middleware. Without it the adapter uses a
detached session: no session cookie is written and every state-changing POST
fails CSRF instead of signing in.

`CurrentUser` and `Authenticated` read `Auth` attached with `.data(auth)` on
the application route. The bearer seam rejects a missing or invalid token with
a native `401` and a `WWW-Authenticate` header; an unavailable store is `503`.

The `examples/auth-poem` crate in the workspace is a runnable demo. The
adapter passes the browser flow and Axum/Poem parity checks.
