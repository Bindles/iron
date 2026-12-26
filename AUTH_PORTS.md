# Rust and Go: one core auth contract, two runtimes

`iron::auth` is the authentication layer built into this framework. The Go
package at [`github.com/Bindles/ironauth`](https://github.com/Bindles/ironauth)
is a second implementation of the same core surface for Go's `net/http`.

They share a **core behaviour contract**, not source code. A person using the
site, a browser holding the cookie, and a JSON client see the same core
operations. The integration seam and the data model are different because Rust
and Go are different hosts. This page is the comparison; the
[canonical Go README](https://github.com/Bindles/ironauth) documents the Go
side.

This page is the long answer. The short one:

| You have | Use | Why |
|---|---|---|
| An iron or axum application in Rust | `iron::auth` | The router mounts in axum, but `Auth` still takes iron's `Database` and `SessionStore`. One install call in iron, five migrations. |
| A Go service on `net/http` | `github.com/Bindles/ironauth/auth` | It is a standalone module with a `Store` seam. No framework, ORM or Rust toolchain. |
| Both, in separate services | Both | They share the core behaviour. They do **not** share a database schema or a wire protocol. API tokens exist in Rust and in the unreleased Go main. |

The canonical Go package is v0.2.2. The `go/` directory in this repository is
the original v0.1.0 core, kept for the porting record and existing users. Its
local module now requires Go 1.25, stores 256-bit session ids only as SHA-256
digests in the backend, and offers opt-in `http.CrossOriginProtection` for
state-changing requests. A password reset rotates the session and invalidates
the older sessions. `POST /auth/login` is registered explicitly; a trailing
slash request is not redirected into the login handler. It
stops before account editing and TOTP; those are in `ironauth` v0.2.2. API
tokens are in neither in-repo Go package; the separate `ironauth` main adds
them ahead of its next release. The in-repo copy now also
keys the login throttle by client IP; published v0.2.2 still keys by account
only, so its per-IP protection is an open gap in the other repository. This page describes the
canonical package unless a sentence says "in-repo v0.1".

## What "same contract" means

These are the rules Rust and the current Go main hold, with the published
v0.2.2 gaps noted. The in-repo v0.1 copy covers the core sign-in, session,
recovery, confirmation, lockout, remember-me, magic-link and Google rules, but
not TOTP or account editing. It and published v0.2.2 have no API tokens:

- Registration, password sign-in, server-side sessions and CSRF on every
  state-changing route.
- Argon2id password hashes, a dummy hash for an unknown email, and one generic
  credential error for an unknown email, a wrong password or a locked account.
- Password recovery, email confirmation, unlock and magic links: random,
  expiring, single-use, stored only as SHA-256 digests.
- Remember-me cookies are separate from the session cookie, hashed at rest and
  revoked by sign-out, password change, lockout and TOTP enrollment.
- Trackable sign-in count, current and last time, and current and last IP.
- Account editing: email, password, account deletion and optional OAuth links,
  with the current password required where the account has one.
- TOTP: RFC 6238, 30-second periods, one period of skew, 6 digits by default,
  recovery codes, and a challenge after password, magic-link or OAuth sign-in.
  A remember cookie never skips the second factor.
- Optional OAuth sign-in (Google, GitHub and Microsoft share one seam) with a
  verified email, PKCE, state bound to the session, the provider subject as
  identity, and no silent adoption of an existing password account.
- The same route names: `/auth/login`, `/auth/register`, `/auth/account`,
  `/auth/totp`, `/auth/password/forgot`, `/auth/password/reset`,
  `/auth/confirmation`, `/auth/unlock`, `/auth/magic`, `/auth/session` and the
  optional `/auth/oauth/{provider}/*` routes (Google, GitHub, Microsoft).
- The same JSON session shape (`user` plus `csrf_token`) and the same error
  shape (`error.message` plus `error.fields`).
- Auth responses set `Cache-Control: no-store`, `X-Content-Type-Options:
  nosniff` and `X-Frame-Options: DENY`. Rust adapters set `Referrer-Policy:
  same-origin`; Go sets `no-referrer` and a restrictive CSP. The header split is
  intentional.

The Rust adapter adds session inventory (`/auth/sessions`, revoke one or the
others) and asks for the current password before a two-factor change. The Go
copy has neither; it is a v0.1/v0.2 port and this file does not claim parity for
them.
- Auth request bodies are capped at 64 KiB.

Rust also ships hashed API bearer tokens: issue, list, revoke, expiry,
last-used time, optional scopes, rotation with overlap, a request guard and
HTML/JSON management routes. The raw value is shown once and only the SHA-256
digest is stored. Canonical Go v0.2.2 and in-repo v0.1 do not have this surface.
The separate Go repository's main adds it ahead of its next release, so
`/auth/api-tokens` exists in both ports there.

The route names and JSON shapes are below. One machine-readable list is the
source for both ports: [`conformance/routes.json`](conformance/routes.json) has
the 17 routes both ports mount. A Rust test and a Go test read the same file and
fail if a listed route stops answering. Routes outside the list are covered by
each port's own tests. The
request and response contract is [`conformance/vectors.json`](conformance/vectors.json):
five cases, run by Rust (`iron: pass`), the in-repo v0.1 Go copy (four
runnable cases, including `auth.scopes`; it skips the token case) and the
`ironauth` main branch (four core cases; `auth.scopes` is `go: absent` until
GSC-20). The canonical Go README has the
full Go route table. Measured numbers for this repository are in the
performance and test sections below; the canonical Go v0.2.2 README publishes
no benchmark table. The host manuals have the local setup: [Rust](AUTH.md) and the
[Go manual](https://ironauth.freebuff.site/docs/readme). The pages are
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
2. adds the `create_auth`, `create_auth_totp`, `create_auth_api_tokens` and `create_auth_audit_events` migrations;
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
application code. The [Go guides](https://ironauth.freebuff.site/docs/guides)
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
| Schema | Five migrations create `users`, `auth_tokens`, `auth_api_tokens`, `auth_totp`, `audit_events` | No migrations; guide supplies `auth_users` and `auth_tokens` | The framework can install tables; a library should not silently migrate an application. |
| Async | `async fn` plus `.await` | Blocking methods plus `context.Context` | Each host's normal concurrency model. |
| Errors | `Result<T, AuthError>` | `(T, error)` with `*auth.Error` | Each language's normal error shape. |
| Session flags | Session cookie flags live on `SessionStore`; `AuthConfig::secure_cookies` controls only the remember cookie | `Config.SecureCookies` marks both the session and remember cookies | Rust shares the session store with controllers; Go owns the store it creates. |
| Login throttle | Account and client IP; the IP budget is four times the account budget | Account and client IP in in-repo v0.1; account only in published v0.2.2 | Both in-repo ports use the socket peer by default; Go opts in with `TrustProxyHeaders`, Rust with `trust_proxy_headers`, only behind a header-overwriting proxy. The published Go package does not have the IP budget yet. |
| API tokens | Hashed bearer tokens, a request guard, expiry, revocation, last-used time and HTML/JSON management routes | In the `ironauth` main branch; not in v0.1 or v0.2.2 | Bearer tokens are in Rust and in the unreleased Go main; the published Go package does not have them yet. |
| Session timeout | `Timeout` may be zero to disable it | `Timeout` always has a value; zero is filled with the default | A deliberate Go guard against an unbounded session. |
| TOTP recovery storage | One `auth_tokens` row per recovery code; one atomic delete spends it | SHA-256 digests on the user row; atomic only when the optional `TOTPRecoveryConsumer` is implemented (canonical v0.2.2; in-repo v0.1 has no TOTP) | The Rust table makes atomicity the only path; Go keeps its schema small and documents the store requirement. |
| Mail | `Mailer` trait; `iron-mail` supplies SMTP and `QueuedAuthMailer`; `iron-jobs` supplies `deliver_later` | `Mailer` plus built-in `SMTPMailer` and bounded `QueueMailer` | Rust already has a job crate; Go keeps the queue in the package. |
| Google switch | Non-default `oauth` Cargo feature | `Config.Google` is nil or set | Feature flags are Rust's build-time tool; Go uses runtime configuration. |
| Providers | Google, GitHub and Microsoft behind one optional seam; no generic OIDC | Google only | Neither port has a generic OIDC verifier, issuer or audience check. |
| Tests | Rust auth suite with `oauth` covers Google and the shared GitHub/Microsoft flow | Canonical Go suite including Google, a stalled SMTP session and TOTP; in-repo v0.1 has 38 core tests | The same risks, not the same test code. |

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

## Security rules

- Passwords: Argon2id, fresh salt, 15-character minimum, no composition rules.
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
- API tokens (Rust and the `ironauth` main branch): random 256-bit bearer
  values, SHA-256 at rest, expiring and revocable, and revoked by a password
  change or reset. Published v0.2.2 and the in-repo v0.1 copy have no
  bearer-token surface.
- Headers: `no-store`, `nosniff` and `X-Frame-Options: DENY` on both. Rust
  uses `Referrer-Policy: same-origin`; Go uses `no-referrer` and a restrictive
  CSP. The host owns CSP in the Rust adapters.

The Rust manual has the [full security model](AUTH.md#security-model). The Go
manual has the [matching model](https://ironauth.freebuff.site/docs/readme#security-model).

## Performance: same machine, different harnesses

Both ports now have committed benchmarks. They measure the same kind of work
on the same Windows host (Intel i5-11400), but with each language's normal
harness, so treat the table as two snapshots, not a controlled ranking.

| Path | Rust `iron::auth` | Go `go/auth` v0.1 |
|---|---:|---:|
| Session check | 1.7–2.3 µs p50 | 571–589 ns/op |
| Session check, parallel | not measured | 438–461 ns/op |
| API-token auth | 2.1–3.4 µs p50 | Rust only |
| Password sign-in | 35–41 ms p50 | 43.7 ms/op |

Rust command:

```bash
cargo bench -p iron-auth-core --bench auth
```

Go command, from `go/`:

```bash
go test ./auth -run '^$' -bench . -benchmem
```

Sign-in is dominated by Argon2id in both ports. The Rust release build verifies
with 19 MiB and two iterations; the Go build uses the same cost. Neither number
is a reason to weaken the hash. The per-request difference is real but small in
absolute terms: at 1 µs, a session check is not the bottleneck in an
application that does database work.

The Rust cells are an older Windows snapshot. The current Linux run is 0.61 µs
for `current_user`, 1.35 µs for API-token auth and about 17 ms for sign-in
(seven interleaved rounds, median). The table measures one core `current_user`
call. The Rust host now skips that call when there is no remember cookie, and
caches the answer for the rest of the request. A public request that never asks
for the user therefore does no auth read. The Go host has no request dispatcher,
so it has no equivalent saving.

The canonical Go v0.2.2 README publishes no benchmark table, so the Go column
above is the in-repo v0.1 harness. Do not treat it as a number for v0.2.2.

## Test evidence

Rust:

```bash
cargo test -p iron-framework --features oauth auth::
cargo test --workspace
```

The auth tests drive the real router with cookies, not mocks of the HTTP layer.
The suite covers the shared contract and the port-specific adapters.

Go:

```bash
go test ./...
go test -race ./...
```

The canonical Go suite uses `httptest` and a real cookie jar. It includes
account editing, concurrent recovery-code use, a stalled SMTP session, the
Google linking rules and the TOTP RFC vector. It has no API-token tests because
v0.2.2 has no API tokens; the `ironauth` main branch adds both. The in-repo `go/` v0.1 suite is smaller: 38 tests for
the core surface and Google, with a PostgreSQL session-backend test.

Neither suite is a security audit. Both projects say so in their own words.

## Choose one for a demo

- **Show the Rust layer** when the story is "auth is part of the framework":
  one `install_auth` call, five migrations, `ctx.current_user()`, and a TOTP
  account page. Run `cargo run -p auth-demo` and open `/auth`.
- **Show the Go layer** when the story is "auth drops into an existing
  `net/http` service": no framework, a `Store` seam and a handler under
  `/auth`. Follow the [Go tutorial](https://ironauth.freebuff.site/docs/tutorial).

Do not show both at once unless the point is the shared contract. They do not
share a database. A user created in one is not a user in the other.

## Moving between them

There is no automatic migration. The route names, JSON shapes and cookie
semantics are close enough to port a client, but the tables are different:

- Rust `users.encrypted_password` corresponds to Go `auth_users.password_hash`.
- Rust `auth_totp` corresponds to the canonical Go user columns `totp_secret`
  and `totp_enabled_at`; in-repo v0.1 has no TOTP table or columns.
- Rust TOTP recovery rows correspond to the canonical Go
  `totp_recovery_hashes` column.
- Both use `auth_tokens` for one-time tokens, with different table ownership.

To move an application, migrate the user and token data in a maintenance
window, force a password reset if the hash format or pepper policy differs,
and re-enroll TOTP if you cannot carry the secret. Treat the secret and
recovery digests as sensitive throughout.

## Shared limits

Both are deliberately one-application auth layers:

- No passkey UI in either port; both manuals say it is out of scope for 1.x.
  The Rust-only `iron-auth-passkey` crate provides WebAuthn ceremonies, but no
  auth route mounts them yet.
- No administrator UI.
- No provider table beyond optional Google.
- No SMS, push or hardware-key second factor.
- No durable session store in the published Go module; the repository checkout
  adds a PostgreSQL `SessionBackend` example. Rust uses the host's session
  store. Without a shared backend, several processes need sticky sessions.
- No security audit. The interface is complete for the documented scope; the
  deployment is still yours to secure.

## Read next

- [The canonical Go README](https://github.com/Bindles/ironauth) — Go routes, JSON, tokens and configuration.
- [The Rust auth manual](AUTH.md) — routes, config, service API, security model.
- [Try the Rust demo](AUTH_DEMO.md) — five minutes from a blank terminal.
- [The Go manual](https://ironauth.freebuff.site/docs/readme) — the
  matching surface for `net/http`.
- [How the Go port was made](https://ironauth.freebuff.site/docs/porting)
  — the module mapping and deliberate changes.
- [One auth contract, two runtimes](AUTH_BLOG.md) — the story behind the two
  ports.
