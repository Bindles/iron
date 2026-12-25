# iron-auth-rocket

The Rocket host for `iron-auth-core`.

It provides two native seams:

- `routes(auth)` (and the `route(auth)` alias) mounts every browser auth route
  below `AuthConfig::path_prefix` (HTML pages, forms, CSRF, cookies, TOTP,
  reset, confirmation, magic links and JSON replies). A `Fairing` installs the
  adapter's server-side session store, keyed by a Rocket private cookie, and
  replies render through `iron-auth-http`, so statuses, redirects, cookies,
  security headers, `HEAD` and the 64 KiB body cap match `iron-auth-axum`,
  `iron-auth-actix` and `iron-auth-poem`.
- `CurrentUser` (a request guard), `current_user(&auth, &jar, sessions)`,
  `Authenticated` and `AuthFailure` cover application routes and the native
  bearer-token seam.

```toml
[dependencies]
iron-auth-rocket = "1.0"
rocket = { version = "0.5", features = ["secrets"] }
```

```rust
use iron_auth_rocket::{routes, CurrentUser, Fairing, RocketSessions};
use rocket::http::CookieJar;
use rocket::{get, routes as rocket_routes, Build, Rocket, State};

#[get("/dashboard")]
fn dashboard(user: CurrentUser) -> String {
    user.user().map(|user| user.email.clone()).unwrap_or_default()
}

pub fn app(auth: iron_auth_core::Auth) -> Rocket<Build> {
    rocket::build()
        .manage(auth.clone())
        .attach(Fairing)
        .mount("/", routes(auth))
        .mount("/", rocket_routes![dashboard])
}

#[get("/whoami")]
async fn whoami(
    auth: &State<iron_auth_core::Auth>,
    jar: &CookieJar<'_>,
    sessions: Option<&State<RocketSessions>>,
) -> String {
    iron_auth_rocket::current_user(auth.inner(), jar, sessions.map(State::inner))
        .await
        .ok()
        .flatten()
        .map(|user| user.email)
        .unwrap_or_default()
}
```

Mount the returned routes at `/`; they already carry `AuthConfig::path_prefix`.
The `Fairing` installs a `RocketSessions` value (a `SessionStore`; the default
`MemorySessionStore` is for one process) into Rocket state and the cookie name
comes from `CookieConfig::session_name`. The session id lives in a Rocket
private cookie and the session data stays on the server. A host with shared
sessions implements `SessionStore` and passes it with
`RocketSessions::from_store` or `RocketSessions::from_arc`; `session_get` and
`session_set` read and write non-auth application keys.

Without the fairing the adapter uses a detached session: no session cookie is
written and every state-changing POST fails CSRF instead of signing in.

`CurrentUser` and `Authenticated` read `Auth` from Rocket state (`manage(auth)`)
and the session from the fairing. The bearer seam rejects a missing or invalid
token with a native `401` and a `WWW-Authenticate` header; an unavailable store
is `503`. `AuthFailure` implements `Responder`; the separate
`Auth::authenticate` / `Auth::authorize` check enforces scopes.

The `examples/auth-rocket` crate in the workspace is a runnable demo. The
adapter passes the browser flow and Axum/Rocket parity checks.
