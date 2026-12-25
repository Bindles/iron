# iron-auth-actix

The Actix Web host for `iron-auth-core`.

It provides two native seams:

- `scope(auth)` mounts every browser auth route below `AuthConfig::path_prefix`
  (HTML pages, forms, CSRF, cookies, TOTP, reset, confirmation, magic links and
  JSON replies). It bridges `actix-session` to the core `Session` trait and
  renders replies through `iron-auth-http`, so statuses, redirects, cookies,
  security headers, `HEAD` and the 64 KiB body cap match `iron-auth-axum`.
- `ActixAuth`, `Authenticated`, `principal_middleware` and `AuthFailure` keep
  the native bearer-token extractor, `FromRequest` principal, `Next`
  middleware and challenge response for API routes.

`CurrentUser` is the extractor for application routes. It reads
`web::Data<ActixAuth>` and the host `actix-session` session.

```toml
[dependencies]
iron-auth-actix = "1.0"
actix-session = { version = "0.12", features = ["memory-session"] }
```

```rust
use actix_session::{storage::MemorySessionStore, SessionMiddleware};
use actix_web::cookie::Key;
use actix_web::{web, App};
use iron_auth_actix::{scope, ActixAuth, CurrentUser};

let sessions = SessionMiddleware::builder(MemorySessionStore::new(), Key::generate())
    .cookie_name("_auth_session".to_string())
    .cookie_secure(false)
    .build();

let app = App::new()
    .app_data(web::Data::new(ActixAuth::new(auth.clone())))
    .wrap(sessions)
    .service(scope(auth))
    .route("/", web::get().to(|user: CurrentUser| async move {
        user.user().map(|user| user.email.clone()).unwrap_or_default()
    }));
```

The `actix-session` cookie name must match `CookieConfig::session_name`; the
core derives the remember cookie as `{session_name}_remember`. The host owns
the session store, the cookie flags and the signing key. The adapter snapshots
the session for the core call and commits only changed keys, so non-auth
application session data survives.

The scope requires the `actix-session` middleware. Without it the core returns
no session cookie and every state-changing POST fails CSRF instead of signing
in. Authentication still works through the bearer seam without a session.

The `examples/auth-actix` crate in the workspace is a runnable demo. The
adapter passes the same browser flow and HTTP parity checks as the Axum host.
