# Rust and Go: one auth contract, two runtimes

`iron::auth` is the authentication layer built into this framework. The Go
package at [`github.com/Bindles/ironauth`](https://github.com/Bindles/ironauth)
is a second implementation of the same surface for Go's `net/http`.

They share a **behaviour contract**, not source code. A person using the site,
a browser holding the cookie, and a JSON client see the same operations. The
integration seam and the data model are different because Rust and Go are
different hosts. The canonical page is
[PARITY.md](https://github.com/Bindles/ironauth/blob/main/PARITY.md); this page
is the longer comparison.

This page is the long answer. The short one:

| You have | Use | Why |
|---|---|---|
| An iron or axum application in Rust | `iron::auth` | The router mounts in axum, but `Auth` still takes iron's `Database` and `SessionStore`. One install call in iron, three migrations. |
| A Go service on `net/http` | `github.com/Bindles/ironauth/auth` | It is a standalone module with a `Store` seam. No framework, ORM or Rust toolchain. |
| Both, in separate services | Both | They implement the same behaviour. They do **not** share a database schema or a wire protocol. |

## What "same contract" means

These are the rules both implementations hold:

- Registration, password sign-in, server-side sessions and CSRF on every
  state-changing route.
- Argon2id password hashes, a dummy hash for an unknown email, and one generic
  credential error for an unknown email, a wrong password or a locked account.
- Password recovery, email confirmation, unlock and magic links: random,
  expiring, single-use, stored only as SHA-256 digests.
- Remember-me cookies are separate from the session cookie, hashed at rest and
  revoked by sign-out, password change, lockout and TOTP enrollment.
- Hashed API bearer tokens: issue, list, revoke, expiry, last-used time, a
  request guard, and HTML/JSON management routes. Only the SHA-256 digest is
  stored; the raw value is shown once.
- Trackable sign-in count, current and last time, and current and last IP.
- Account editing: email, password and the optional Google link, with the
  current password required where the account has one.
- TOTP: RFC 6238, 30-second periods, one period of skew, 6 digits by default,
  recovery codes, and a challenge after password, magic-link or Google sign-in.
  A remember cookie never skips the second factor.
- Optional Google one-click with a verified email, PKCE, state bound to the
  session, the provider subject as identity, and no silent adoption of an
  existing password account.
- The same route names: `/auth/login`, `/auth/register`, `/auth/account`,
  `/auth/totp`, `/auth/api-tokens`, `/auth/password/forgot`,
  `/auth/password/reset`, `/auth/confirmation`, `/auth/unlock`, `/auth/magic`,
  `/auth/session` and the optional `/auth/oauth/google/*` routes.
- The same JSON session shape (`user` plus `csrf_token`) and the same error
  shape (`error.message` plus `error.fields`).
- Auth responses set `Cache-Control: no-store`, `X-Content-Type-Options:
  nosniff` and `X-Frame-Options: DENY`. Rust adapters set `Referrer-Policy:
  same-origin`; Go sets `no-referrer` and a restrictive CSP. The header split
  is recorded in the [port contract](https://github.com/Bindles/ironauth/blob/main/PARITY.md).
- Auth request bodies are capped at 64 KiB.

The route list, JSON fields and throttle budgets are in
[PARITY.md](https://github.com/Bindles/ironauth/blob/main/PARITY.md). Measured
numbers and the commands that reproduce them are in
[PERFORMANCE.md](https://github.com/Bindles/ironauth/blob/main/PERFORMANCE.md).
The host manuals have the local setup: [Rust](AUTH.md) and the
[Go manual](https://ironauth-oa2pif.freebuff.site/docs/readme). The pages are
deliberately self-contained HTML; no JavaScript is required. The exact markup
is not a compatibility promise; the operations and response data are.

## Why two ports exist

The Rust module came first, as part of iron. It uses iron's typed ORM, session
store, axum router and template layer. Splitting it into a separate crate would
mean inventing a second set of traits and rewriting the service around them, so
it stays inside the framework.

The Go package started from the opposite constraint: a Go team wanted the same
Devise-shaped surface without Rust, a framework or an ORM. The port kept the
behaviour and replaced the host:

- traits became interfaces;
- `async` and `Result` became synchronous methods, `context.Context` and
  `(value, error)`;
- the ORM became the `Store` interface;
- the axum router became an `http.ServeMux`;
- Cargo features and migrations became configuration fields and application
  schema.

There is no shared runtime core. Rust and Go cannot share implementation code
without FFI or a network service. A network auth service would take the session
and user records out of the application, add a hop to every request and make
the local transaction story worse. Two local libraries, one behaviour
contract, is the smaller design.

## How each one fits

### Rust: inside the host application

```rust
use iron::prelude::*;

let mut app = Application::new("notes");
app.install_auth(AuthConfig::default())?;
app.migrate().await?;
```

`install_auth` does three things together:

1. builds `Auth` on the application's `Database` and `SessionStore`;
2. adds the `create_auth` and `create_auth_totp` migrations;
3. mounts the auth router under `/auth`.

The service is also available on its own:

```rust
use std::sync::Arc;
use iron::auth::{Auth, AuthConfig};
use iron::orm::Database;
use iron::session::SessionStore;

let auth = Auth::new(
    Database::memory(),
    Arc::new(SessionStore::new("_app_session", 36_000)),
    AuthConfig::default(),
)?;
let router = auth.router(); // already includes /auth
```

A controller reads the current user through the same pipeline:

```rust
let user = self.ctx.current_user().await?;
```

The Rust module owns the schema because the framework owns migrations. The
tables are `users`, `auth_tokens`, `auth_api_tokens` and `auth_totp`.

### Go: a handler beside the application

```go
cfg := auth.DefaultConfig()
cfg.AppName = "notes"
cfg.BaseURL = "https://notes.example"

a, err := auth.New(cfg)
if err != nil {
    log.Fatal(err)
}

mux := http.NewServeMux()
mux.Handle("/auth", a.Handler())
mux.Handle("/auth/", a.Handler())
```

The Go package does not own migrations, a database or a template engine.
`auth.New` uses the `Store` in `Config.Store` (a `MemoryStore` by default) and
the `SessionStore` in `Config.Sessions`. The application shares the session:

```go
sess := a.Sessions().Load(r)
user, err := a.CurrentUser(r.Context(), sess)
a.Sessions().Commit(sess, w)
```

The Go module owns the behaviour, not the storage. A production SQL store is
application code. The [Go guides](https://ironauth-oa2pif.freebuff.site/docs/guides)
include a PostgreSQL schema and the concurrency rules for `Store`.

## The same sign-in, step by step

| Step | Rust | Go |
|---|---|---|
| 1. Read the cookie | `SessionStore::load` | `Sessions().Load(r)` |
| 2. Verify CSRF | auth router, before the action | auth handler, before the action |
| 3. Verify the password | Argon2id, dummy hash for an unknown email | Argon2id, dummy hash for an unknown email |
| 4. Check lockout and throttle | account row, per-account and per-IP windows | account row, per-account and per-IP windows |
| 5. Rotate the session | new id and CSRF token | new id and CSRF token |
| 6. Create the remember cookie | separate hashed token | separate hashed token |
| 7. Answer | HTML redirect or JSON | HTML redirect or JSON |

A TOTP account stops after step 5. Both implementations store a short-lived
challenge in the session and return `totp_required: true`. No authenticated
session exists until the code succeeds. A password reset that would otherwise
sign in also stops at the challenge.

## Where they differ, and why

| Area | Rust | Go | Why it differs |
|---|---|---|---|
| Distribution | Module in the `iron` crate | Standalone Go module | Rust's router is axum, but `Auth` still takes iron's database and session store; Go must stand alone. |
| Persistence | `Database` with memory, JSON, SQLite, PostgreSQL or MySQL | `Store` interface; `MemoryStore` is included | Rust's host already has adapters; Go applications often own their SQL layer. |
| Schema | Three migrations create `users`, `auth_tokens`, `auth_api_tokens`, `auth_totp` | No migrations; guide supplies `auth_users`, `auth_tokens` and `auth_api_tokens` | The framework can install tables; a library should not silently migrate an application. |
| Async | `async fn` plus `.await` | Blocking methods plus `context.Context` | Each host's normal concurrency model. |
| Errors | `Result<T, AuthError>` | `(T, error)` with `*auth.Error` | Each language's normal error shape. |
| Session flags | Session cookie flags live on `SessionStore`; `AuthConfig::secure_cookies` controls only the remember cookie | `Config.SecureCookies` marks both the session and remember cookies | Rust shares the session store with controllers; Go owns the store it creates. |
| Login throttle | Account and client IP; the IP budget is four times the account budget | Account and client IP; the same four-times budget | Both use the socket peer by default; Go opts in with `TrustProxyHeaders`, Rust with `trust_proxy_headers`, only behind a header-overwriting proxy. |
| API tokens | Hashed bearer tokens, a request guard, expiry, revocation, last-used time and HTML/JSON management routes | Same, including list/issue/revoke routes | No difference in the contract; only the page markup and storage shape differ. |
| Session timeout | `Timeout` may be zero to disable it | `Timeout` always has a value; zero is filled with the default | A deliberate Go guard against an unbounded session. |
| TOTP recovery storage | One `auth_tokens` row per recovery code; one atomic delete spends it | SHA-256 digests on the user row; atomic only when the optional `TOTPRecoveryConsumer` is implemented | The Rust table makes atomicity the only path; Go keeps its schema small and documents the store requirement. |
| Mail | `Mailer` trait; `iron-mail` supplies SMTP; `iron-jobs` supplies `deliver_later` | `Mailer` plus built-in `SMTPMailer` and bounded `QueueMailer` | Rust already has a job crate; Go keeps the queue in the package. |
| Google switch | Non-default `oauth` Cargo feature | `Config.Google` is nil or set | Feature flags are Rust's build-time tool; Go uses runtime configuration. |
| Tests | Rust auth suite with `oauth`; 18 cover Google | Go suite including Google, a stalled SMTP session and API tokens | The same risks, not the same test code. |

### The recovery-code difference is real

A recovery code is a password. Two concurrent requests must not both spend it.

Rust stores each SHA-256 digest as its own `auth_tokens` row. Spending a code is
one delete of one row. There is no read-then-write window.

Go stores the digests on the user row. `MemoryStore` implements the optional
`TOTPRecoveryConsumer` and removes one digest under its lock. A custom `Store`
that serves concurrent requests must implement the same interface. Without it,
the service falls back to a read-then-write, and two requests can spend one
code. The Go manual and guides say this next to the interface because it is a
store requirement, not a detail the library can hide.

This is the clearest example of the design rule: keep the behaviour identical,
name the seam the host must provide, and do not pretend the seam is not there.

## Security rules that stay identical

- Passwords: Argon2id, fresh salt, 12-character minimum, no composition rules.
- Sessions: opaque, server-side, `HttpOnly` and `SameSite=Lax`; id and CSRF
  token rotate on sign-in and reset.
- One-time tokens: random, expiring, single-use, SHA-256 at rest.
- CSRF: every state-changing POST, body field or `X-CSRF-Token`, constant-time
  comparison.
- Lockout: consecutive failures lock the account, increment the session version
  and revoke remember tokens.
- Login throttling: both ports key the account and the client IP, with an IP
  budget four times the account budget, so a spray across many addresses is
  stopped without making a shared office IP as strict as a single account. A
  success clears the account window only.
- Enumeration: the same response for an unknown email, a wrong password and a
  locked account; the same answer for recovery, confirmation and magic-link
  requests whether or not the address exists.
- Google: verified email required; subject is the identity; no anonymous
  adoption of an existing password account; a locked account never gets a
  session; TOTP still applies.
- API tokens: random 256-bit bearer values, SHA-256 at rest, expiring and
  revocable, and revoked by a password change or reset.
- Headers: `no-store`, `nosniff` and `X-Frame-Options: DENY` on both. Rust
  uses `Referrer-Policy: same-origin`; Go uses `no-referrer` and a restrictive
  CSP. The host owns CSP in the Rust adapters.

The Rust manual has the [full security model](AUTH.md#security-model). The Go
manual has the [matching model](https://ironauth-oa2pif.freebuff.site/docs/readme#security-model).

## Performance: no head-to-head claim

There is no Rust-vs-Go auth benchmark in this repository. Sign-in cost is
dominated by Argon2id, not by the router or the language, and a count without
the workload, machine and command is not evidence. The framework's performance
page measures request-pipeline workloads, not a comparison with the Go package.

What can be said: neither version adds a network hop to authentication, both
keep sessions local, and both run password verification outside any response
body. Measure the full application if response time matters.

## Test evidence

Rust:

```bash
cargo test -p iron --features oauth auth::
cargo test --workspace
```

The auth tests drive the real router with cookies, not mocks of the HTTP layer.
The suite covers the shared contract and the port-specific adapters.

Go:

```bash
go test ./...
go test -race ./...
```

The Go suite uses `httptest` and a real cookie jar. It includes API tokens and
their management routes, concurrent recovery-code use, a stalled SMTP session,
the Google linking rules and the TOTP RFC vector.

Neither suite is a security audit. Both projects say so in their own words.

## Choose one for a demo

- **Show the Rust layer** when the story is "auth is part of the framework":
  one `install_auth` call, three migrations, `ctx.current_user()`, and a TOTP
  account page. Run `cargo run -p auth-demo` and open `/auth`.
- **Show the Go layer** when the story is "auth drops into an existing
  `net/http` service": no framework, a `Store` seam and a handler under
  `/auth`. Follow the [Go tutorial](https://ironauth-oa2pif.freebuff.site/docs/tutorial).

Do not show both at once unless the point is the shared contract. They do not
share a database. A user created in one is not a user in the other.

## Moving between them

There is no automatic migration. The route names, JSON shapes and cookie
semantics are close enough to port a client, but the tables are different:

- Rust `users.encrypted_password` corresponds to Go `auth_users.password_hash`.
- Rust `auth_totp` corresponds to the Go user columns `totp_secret` and
  `totp_enabled_at`.
- Rust TOTP recovery rows correspond to the Go `totp_recovery_hashes` column.
- Both use `auth_tokens` for one-time tokens, with different table ownership.

To move an application, migrate the user and token data in a maintenance
window, force a password reset if the hash format or pepper policy differs,
and re-enroll TOTP if you cannot carry the secret. Treat the secret and
recovery digests as sensitive throughout.

## Shared limits

Both are deliberately one-application auth layers:

- No WebAuthn or passkeys; the cross-port decision is
  [DECISIONS.md](https://github.com/Bindles/ironauth/blob/main/DECISIONS.md).
- No administrator UI.
- No provider table beyond optional Google.
- No SMS, push or hardware-key second factor.
- No durable session store in the published Go module; the repository checkout
  adds a PostgreSQL `SessionBackend` example. Rust uses the host's session
  store. Without a shared backend, several processes need sticky sessions.
- No security audit. The interface is complete for the documented scope; the
  deployment is still yours to secure.

## Read next

- [The port contract](https://github.com/Bindles/ironauth/blob/main/PARITY.md) — routes, JSON, throttle and headers.
- [The Rust auth manual](AUTH.md) — routes, config, service API, security model.
- [Try the Rust demo](AUTH_DEMO.md) — five minutes from a blank terminal.
- [The Go manual](https://ironauth-oa2pif.freebuff.site/docs/readme) — the
  matching surface for `net/http`.
- [How the Go port was made](https://ironauth-oa2pif.freebuff.site/docs/porting)
  — the module mapping and deliberate changes.
- [One auth contract, two runtimes](AUTH_BLOG.md) — the story behind the two
  ports.
