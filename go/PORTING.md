# How the Go port was made

This is the creation record for `go/auth`. It explains where the code came
from, how the Rust implementation was mapped to Go, what was kept on purpose
and what was left behind.

The port is not a line-by-line translation. Rust and Go solve different parts
of the problem in different ways: Rust has traits, async and a typed ORM; Go has
interfaces, `context` and `net/http`. The goal was to keep the **auth
behaviour** and let each language hold it in its own shape.

## Where it came from

The source of truth is the Rust auth module in
[`crates/iron/src/auth/`](https://github.com/Bindles/iron/tree/main/crates/iron/src/auth/):

| Rust module | What it owns | Go file |
|---|---|---|
| `config.rs` | policy, defaults, Google client | `types.go` (`Config`, `GoogleConfig`) |
| `error.rs` | user-facing failures | `types.go` (`Error`) |
| `user.rs` | account row and public view | `types.go` (`User`, `PublicUser`) |
| `token.rs` | purpose-scoped token values | `types.go`, `auth.go` |
| `mailer.rs` | delivery seam and memory mailer | `types.go` (`Mailer`, `MemoryMailer`) |
| `service.rs` | register, sign in, reset, confirm, lockout, magic links | `auth.go` |
| `http.rs` | routes, CSRF, JSON/HTML replies, cookies | `http.go` |
| `page.rs` | self-contained HTML pages | `http.go` |
| `oauth.rs` | Google authorization code + PKCE | `oauth.go` |
| `migration.rs` | the `auth_tokens` table | not ported; see [GUIDES.md](GUIDES.md) |
| `tests.rs` | 36 Rust tests | `auth_test.go`, `session_backend_test.go` and the PostgreSQL integration test (38 Go tests) |

The Go port lives in its own Go module, `github.com/Bindles/iron/go`, so an
application can fetch the package without a Rust toolchain or the rest of the
iron framework. It was landed with the framework snapshot commit that added
the `go/` directory; this document is the design record, not a day-by-day
diary.

## The mapping

| Rust | Go |
|---|---|
| `AuthConfig` struct | `Config` struct |
| `Auth::new(db, sessions, config)` | `auth.New(config)` |
| `Arc<dyn Mailer>` | `Mailer` interface |
| `Adapter`/ORM user table | `Store` interface |
| `SessionStore` | `SessionStore` |
| `Session` + `authenticity_token` | `Session` + `CSRF()` |
| `async fn` + `.await` | synchronous methods + `context.Context` |
| `Result<T, AuthError>` | `(T, error)` with `*auth.Error` |
| `serde` JSON errors | `map[string]any` / `jsonReply` |
| ERB-like pages | Go string templates in `http.go` |
| `println!`/tracing | caller's logger; no package logging |

The service methods keep the same names in spirit: `Register`, `SignIn`,
`CurrentUser`, `Resume`, `SignOut`, `RequestPasswordReset`, `ResetPassword`,
`Confirm`, `ResendConfirmation`, `RequestUnlock`, `Unlock`,
`RequestMagicLink`, `MagicSignIn`, `GoogleStart`, `GoogleCallback`.

## What was kept

These invariants are the reason the port exists. They are enforced in Go and
covered by tests:

- **Argon2id**, 19 MiB, 2 iterations, 32-byte key, random 16-byte salt, encoded
  as a PHC string.
- **Dummy hash verification** for an unknown email, so the unknown-email and
  wrong-password paths cost roughly the same.
- **Opaque server-side sessions**. The id and CSRF token rotate on sign-in and
  reset; the old store entry is retired.
- **Generic credential errors**, generic reset/confirmation/unlock/magic
  answers, and no account-existence signal from mail delivery.
- **Hashed one-time tokens**: SHA-256 digests at rest, a purpose on every
  token, single use, expiry checked on consume.
- **CSRF** on every state-changing route, in the form or `X-CSRF-Token`,
  compared in constant time.
- **Lockout**: `MaxAttempts` failures lock the account, increment
  `session_version`, and revoke remember tokens.
- **Trackable**: sign-in count, current/last time and IP.
- **Remember-me**: a hashed, expiring, reusable token in a separate cookie;
  signing in without remember retires the presented cookie.
- **Google rules**: the provider subject wins over the address; an anonymous
  callback never adopts an existing password account; explicit linking needs a
  signed-in account with a matching address; a changed address rehomes only to
  an unused address and revokes links sent to the old one; a locked account
  never receives a session; `email_verified` is required.
- **Headers**: `no-store`, `no-referrer`, `X-Frame-Options: DENY`, a
  restrictive CSP, `HttpOnly`, `SameSite=Lax`.

## What changed on purpose

- **No ORM.** The Rust service uses iron's database handle. The Go port takes a
  `Store` interface and ships a memory store. A SQL adapter is application
  code; [GUIDES.md](GUIDES.md) has the schema and the concurrency contract.
- **Session persistence is a backend seam.** `SessionStore` keeps the cookie
  and request behavior; `SessionBackend` persists records. Memory is the
  default and [`auth/postgres`](auth/postgres/README.md) is the shared example.
  `Commit` now returns an error so a failed write fails closed.
- **No framework.** The HTTP surface is a `*http.ServeMux`. The pages are
  strings, not a template engine. The package imports only `net/http`, the
  standard library and `golang.org/x/crypto/argon2`.
- **No build tags.** Google is enabled by setting `Config.Google`; a nil value
  removes the two OAuth routes. Rust uses an `oauth` Cargo feature.
- **No async runtime.** Methods take `context.Context` and block. The caller's
  server owns concurrency.
- **No package-level logging.** Delivery errors are returned; the caller
  decides what to log. Auth mail bodies never go through a logger.
- **One remember token per account.** Issuing a new one deletes the previous
  one. This matches the Rust port and Devise's single remembered device
  behaviour, and it is stated in the README.
- **`Timeout` cannot be disabled with zero.** `New` fills zero durations with
  defaults. Rust uses `Duration::ZERO` to disable the session timeout; the Go
  port always has a timeout. Set a very large value if an application needs
  effectively no timeout, and understand the trade-off.
- **`Sessions.MaxAge` stays the caller's value.** The first Go draft overwrote
  it with `Timeout`. That silently changed an application's cookie policy, so
  the final code respects the store the caller passes. `SecureCookies` still
  upgrades the store's `Secure` flag.
- **`AfterSignOutPath` derives from `PathPrefix`.** The first draft hard-coded
  `/auth/login`, so a custom prefix sent users to the wrong page after sign-out.
- **Strict session parsing.** `CurrentUser` uses `strconv.ParseInt`, not
  `fmt.Sscanf`, so `12junk` is not a user id.

## The test port

The Rust auth suite has 45 tests across the service, HTTP layer, OAuth and the
migration. The Go v0.1 suite has 38, organised around the same core risks:

- HTTP flows with `httptest` and a real cookie jar: register, sign in, session,
  logout, CSRF rejection.
- JSON bodies, the Google button, and the absence of Google routes by default.
- Reset single use and expiry, confirmation, lockout, unlock and throttling.
- Stale credential snapshots and session revocation.
- Remember-me resume and the stale-cookie case.
- Every Google linking rule: new account, existing password account, mismatched
  address, another account's subject, an address change, a first-login race.
- Memory-store uniqueness and field-only updates.
- Session regeneration, throttle-map capacity, validation and the session
  policy.
- Backend expiry and pruning, rotation through a custom backend, a save failure
  that writes no cookie, a load failure that answers 503, and two stores that
  share one session.

The tests use a fake Google exchanger and `MemoryMailer`; nothing in the unit
suite needs a network or a database. The package's `go test -race ./...` run is
part of the release check.

## Performance

The hot read path is benchmarked in `auth/bench_test.go`:

```bash
cd go
go test ./auth -run '^$' -bench . -benchmem
```

On the reference Windows host, `BenchmarkCurrentUser` is 571–589 ns/op with two
allocations; the parallel variant is 438–461 ns/op. `MemoryStore` uses a
`sync.RWMutex` so session checks share the read lock. Session values are written
with `strconv.FormatInt`, not `fmt.Sprintf`, and `CurrentUser` parses the stored
session version once with `strconv.Atoi` and compares integers. The read path
therefore does not build a version string on every request. The Go compiler
already kept the old comparison at two allocations, so the benchmark did not
move; this is parity with the Rust service, not a Go speed claim.
Sign-in is dominated by Argon2id (43.7 ms/op) and is not optimized by weakening
the hash.

This is the v0.1 copy. Its benchmark covers the core session path only; API
tokens, TOTP and account editing are in the canonical `ironauth` v0.2.2 module,
not here.

## What the port does not do

It does not port the ORM, migrations, templates, the Rust `Auth` middleware for
iron controllers, or the `oauth` Cargo feature boundary. It does not add
WebAuthn, TOTP, an admin UI or a multi-provider table. Those are application
products or policy, not auth core.

## How to extend it

- **Another database:** implement `Store`. Follow the four concurrency rules in
  [GUIDES.md](GUIDES.md).
- **Another mail provider:** implement `Mailer`, or wrap a function with
  `MailerFunc` from the guides.
- **Another OAuth provider:** implement `GoogleExchanger` for tests, or add a
  provider-specific exchanger and a second callback route. The current service
  is deliberately Google-shaped; a provider table is a larger change.
- **A different shared session store:** implement `SessionBackend` and pass it
  to `NewSessionStoreWithBackend`. The PostgreSQL example is the reference; the
  cookie and request behavior stay in `SessionStore`.
- **Another page design:** the HTML builders are in `http.go`; keep the CSRF
  field and the `no-store` headers.
