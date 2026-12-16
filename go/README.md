# iron auth for Go (legacy v0.1.0)

> **Legacy manual:** the port now lives at
> [github.com/Bindles/ironauth](https://github.com/Bindles/ironauth) with a
> [documentation site](https://ironauth.freebuff.site/). New projects
> should use `github.com/Bindles/ironauth/auth@v0.2.2`, which adds account
> editing, TOTP and SMTP or queued mail. This page documents the `go/` copy at
> tag `go/v0.1.0`, which remains available for existing users. The local
> checkout also contains the unpublished pluggable session backend in
> [`auth/postgres`](auth/postgres/README.md).

**A Devise-shaped authentication layer for `net/http`.**

Registration, Argon2id passwords, server-side sessions, CSRF, password
recovery, confirmation, lockout, throttling, remember-me, tracking and magic
links. Optional Google one-click auth is off by default. The package depends on
`net/http`, the standard library and `golang.org/x/crypto/argon2`; it does not
import a web framework, an ORM or a template engine.

- **Version:** v0.1.0
- **Go:** 1.25 or newer
- **Tests:** 53 top-level tests, all passing (`go test ./...`); `go vet ./...`
  and `go test -race ./...` pass under Go 1.25.7. The live PostgreSQL tests are
  opt-in; see [`auth/postgres`](auth/postgres/README.md).
- **License:** MIT

## Install it

In another Go project:

```bash
go get github.com/Bindles/iron/go/auth@v0.1.0
```

The repository is public and the module lives in the `go/` directory. The
module path is `github.com/Bindles/iron/go`; the package is
`github.com/Bindles/iron/go/auth`. The tag is `go/v0.1.0` (Go's convention for
a module in a subdirectory).

To work from a checkout of this repository instead:

```bash
cd go
go test ./...
```

Use a `replace` when the other project should track the checkout:

```bash
go mod edit -replace github.com/Bindles/iron/go=../iron/go
```

## Quick start

```go
package main

import (
	"log"
	"net/http"

	"github.com/Bindles/iron/go/auth"
)

func main() {
	cfg := auth.DefaultConfig()
	cfg.AppName = "notes"
	cfg.BaseURL = "http://localhost:3000" // the public origin in production
	cfg.Mailer = auth.NewMemoryMailer()   // replace with a real delivery adapter

	a, err := auth.New(cfg)
	if err != nil {
		log.Fatal(err)
	}

	mux := http.NewServeMux()
	mux.Handle("/auth", a.Handler())  // the handler owns PathPrefix
	mux.Handle("/auth/", a.Handler())
	mux.Handle("/", http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		sess := a.Sessions().Load(r)
		user, err := a.CurrentUser(r.Context(), sess)
		if err != nil {
			http.Error(w, "authentication is unavailable", http.StatusServiceUnavailable)
			return
		}
		if err := a.Sessions().CommitContext(r.Context(), sess, w); err != nil {
			http.Error(w, "session is unavailable", http.StatusServiceUnavailable)
			return
		}
		if user == nil {
			http.Redirect(w, r, "/auth/login", http.StatusSeeOther)
			return
		}
		w.Header().Set("Content-Type", "text/plain; charset=utf-8")
		w.Write([]byte("Hello, " + user.Email + "\n"))
	}))

	log.Fatal(http.ListenAndServe(":3000", mux))
}
```

Open <http://localhost:3000/auth/login>. Create an account; the handler signs
it in unless `Confirmable` is on. The rest of the application shares the same
session store.

The handler writes an `HttpOnly`, `SameSite=Lax` session cookie. The default
store keeps sessions in memory, which is correct for one process and tests; a
restart signs everyone out.

## Share the session

```go
sess := a.Sessions().Load(r)
user, err := a.CurrentUser(r.Context(), sess)
// ... render, authorize ...
if err := a.Sessions().CommitContext(r.Context(), sess, w); err != nil {
	http.Error(w, "session is unavailable", http.StatusServiceUnavailable)
	return
}
```

`CommitContext` passes the request context to the backend. `Commit` keeps the
older signature and uses a background context for compatibility.

`Session` is explicit so one request can carry application state and auth state
through one cookie. `Load` creates an empty session when the cookie is absent
or expired; `Commit` saves the values and writes the cookie when the session is
new. Values are strings. The auth keys are private to the package; use your own
prefix for application keys.

Load and commit the session before writing the response body: `http.SetCookie`
cannot add a header after `WriteHeader` has run. A loaded session that already
has a cookie usually needs no new `Set-Cookie`, but committing before the first
write keeps the rule simple.

## What the handler does

`Handler()` returns a `*http.ServeMux` with every route under `Config.PathPrefix`
(default `/auth`). It serves self-contained HTML and the same routes as JSON
when the client sends `Accept: application/json`, or sends a JSON body with
`Content-Type: application/json`.

The handler:

- loads the session and the current user on every request;
- resumes a remembered browser from its hashed remember token;
- verifies CSRF on every state-changing route;
- can also apply Go 1.25's fetch-metadata check with
  `Config.CrossOriginProtection`; it is off by default;
- commits the session and remember cookie after the action;
- sets `Cache-Control: no-store`, `Referrer-Policy: no-referrer`,
  `X-Frame-Options: DENY` and a restrictive CSP.

Request bodies are capped at 64 KiB. The HTML pages use no JavaScript and no
external assets.

## Service API

The HTTP layer is a thin adapter over these methods. `ctx` is a
`context.Context`; `sess` is `*Session` from `a.Sessions().Load(r)`.

```go
a.Register(ctx, email, password, confirmation) (PublicUser, error)
a.SignIn(ctx, email, password, remember, ip, sess) (*SignIn, error)
a.CurrentUser(ctx, sess) (*PublicUser, error)
a.Resume(ctx, rememberToken, sess) (*PublicUser, error)
a.SignOut(ctx, user, sess) error
a.RequestPasswordReset(ctx, email) error
a.ResetPassword(ctx, token, password, confirmation, sess) (PublicUser, error)
a.Confirm(ctx, token) (PublicUser, error)
a.ResendConfirmation(ctx, email) error
a.RequestUnlock(ctx, email) error
a.Unlock(ctx, token) (PublicUser, error)
a.RequestMagicLink(ctx, email) error
a.MagicSignIn(ctx, token, sess) (*SignIn, error)
a.GoogleStart(sess) (string, error)          // only when Google is configured
a.GoogleCallback(ctx, code, state, ip, sess) (*SignIn, error)
```

`SignIn` returns the user and, when `remember` is true, a raw remember token
exactly once. Only its SHA-256 digest is stored. `SignOut` destroys the session
and revokes every remember token for the account. `RevokeRemember` disposes of
one token without ending the session.

Errors are `*auth.Error` values with an HTTP `Status`, a user-facing `Message`
and optional field errors:

```go
var authErr *auth.Error
if errors.As(err, &authErr) {
	// authErr.Status, authErr.Message, authErr.Fields
}
```

## Routes

Routes live under `Config.PathPrefix` (default `/auth`). Send
`Accept: application/json`, or a JSON body with `Content-Type:
application/json`, for JSON.

| Methods | Path | Purpose |
|---|---|---|
| `GET` | `/auth` | Redirect to sign-in or home |
| `GET`, `POST` | `/auth/login` | Sign-in page and action |
| `GET`, `POST` | `/auth/register` | Registration page and action |
| `POST` | `/auth/logout` | Revoke the session and remember token |
| `GET`, `POST` | `/auth/password/forgot` | Request a reset link |
| `GET`, `POST` | `/auth/password/reset` | Reset page and action |
| `GET`, `POST` | `/auth/confirmation` | Confirm with `?token=`, resend without |
| `GET`, `POST` | `/auth/unlock` | Unlock with `?token=`, request without |
| `GET`, `POST` | `/auth/magic` | Magic-link page, request and sign-in |
| `GET` | `/auth/session` | Current user and CSRF token |
| `GET` | `/auth/oauth/google/start` | Optional Google consent redirect |
| `GET` | `/auth/oauth/google/callback` | Optional Google callback |

The two OAuth routes are registered **only** when `Config.Google` is non-nil.
Unknown paths under the prefix get the handler's 404 page.

JSON session response:

```json
{"user":{"id":1,"email":"ada@example.com","confirmed":true,"locked":false},"csrf_token":"…"}
```

Errors use `{"error":{"message":"…","fields":{"email":"…"}}}`. Mutations require
`authenticity_token` in the form or `X-CSRF-Token` in the header. A JSON client
should call `GET /auth/session` first to get the cookie and the token.

## Configuration

`DefaultConfig()` is the simple, safe profile. `New` validates it and fills
empty fields.

| Field | Default | Meaning |
|---|---|---|
| `AppName` | `"iron"` | Name in pages and mail |
| `BaseURL` | `http://localhost:3000` | Absolute origin for mail links; set the public origin in production |
| `PathPrefix` | `/auth` | Mount point; must start with `/` and must not end with `/` |
| `Confirmable` | `false` | Require email confirmation before sign-in |
| `AllowUnconfirmedAccessFor` | `0` | Grace period for an unconfirmed account |
| `ResetWithin` | 15 minutes | Reset-link lifetime |
| `ConfirmationWithin` | 3 days | Confirmation-link lifetime |
| `UnlockIn` | 1 hour | Unlock-link lifetime and lockout duration |
| `MagicWithin` | 15 minutes | Magic-link lifetime |
| `RememberFor` | 30 days | Remember-cookie lifetime |
| `Timeout` | 30 minutes | Absolute server-side session lifetime |
| `MaxAttempts` | 5 | Bad passwords before lockout |
| `MinPasswordLength` | 15 | Minimum, in Unicode code points; NIST single-factor floor |
| `MaxPasswordLength` | 128 | Maximum, in Unicode code points |
| `SecureCookies` | `false` | `Secure` on the session and remember cookies |
| `ProtectFromForgery` | `true` | Verify the session authenticity token |
| `SignInAfterReset` | `false` | Start a session after a reset |
| `AfterSignInPath` | `/` | HTML redirect after sign-in |
| `AfterSignOutPath` | derived | HTML redirect after sign-out; defaults to `<PathPrefix>/login` |
| `ThrottleAttempts` | 10 | Attempts allowed per key in the window |
| `ThrottleWindow` | 5 minutes | Per-email cool-down window |
| `Google` | `nil` | Optional Google OAuth client |
| `Store` | `NewMemoryStore()` | Persistence seam |
| `Mailer` | no-op | Delivery seam |
| `Sessions` | `NewSessionStore("_iron_session", Timeout)` | Shared session store |
| `Now` | `time.Now` | Injectable clock for tests |

Several fields need a sentence:

- **`BaseURL`** must be the public origin in production. The default points at
  localhost, so reset, confirmation, unlock and magic links would otherwise
  send users to their own machine.
- **`Sessions.MaxAge`** belongs to the store you pass in. `New` does not
  overwrite it. A zero value makes the browser cookie a session cookie and
  disables expiry of the server-side entry. Auth state still times out after
  `Timeout` in `CurrentUser`, but application values stored in a zero-age
  session live until the process exits. Use a positive age for a bounded
  store.
- **`SecureCookies`** marks both the shared session cookie and the separate
  remember cookie `Secure` when true. It never clears an existing `Secure`.
- **`AfterSignOutPath`** is derived from `PathPrefix` when it is empty. Set it
  explicitly to send users somewhere else.

## Store and Mailer seams

```go
type Store interface {
	CreateUser(context.Context, *User) error
	UpdateUser(context.Context, *User) error
	UpdateUserFields(context.Context, int64, map[string]any) error
	UserByID(context.Context, int64) (*User, error)
	UserByEmail(context.Context, string) (*User, error)
	UserByOAuthSubject(context.Context, string, string) (*User, error)
	CreateToken(context.Context, *Token) error
	Token(context.Context, string, string) (*Token, error)
	ConsumeToken(context.Context, string, string) (*Token, error)
	DeleteToken(context.Context, string) error
	DeleteTokens(context.Context, int64, string) error
}
```

The contract matters as much as the method names:

- `UpdateUserFields` must update only the named columns and apply the same
  unique-email and unique-subject checks as `UpdateUser`. Auth uses it so a
  concurrent reset or sign-in counter is not overwritten by a whole-row save.
  Field names are the snake_case user columns: `email`, `password_hash`,
  `failed_attempts`, `locked_at`, `session_version`, `confirmed_at`,
  `sign_in_count`, `current_sign_in_at`, `current_sign_in_ip`,
  `last_sign_in_at`, `last_sign_in_ip`, `oauth_provider`, `oauth_subject`.
- `ConsumeToken` must atomically look up and delete, so a reset link cannot be
  replayed by two concurrent requests. Return `ErrNotFound` for an unknown
  digest or a digest issued for another purpose.
- `UserByOAuthSubject` finds a linked provider identity by its stable subject,
  not the address the provider currently reports.
- `CreateUser` and `UpdateUser` must reject a duplicate normalized email and a
  duplicate provider subject with `ErrConflict`.
- Store times in UTC. Normalize email with `auth.NormalizeEmail` before a
  lookup or a write; the service already does this for its own calls.

`MemoryStore` is included for tests and prototypes and enforces the same rules.
`GUIDES.md` has a PostgreSQL schema and the concurrency checklist.

`Mailer` has one method, `Deliver(context.Context, Email) error`.
`MemoryMailer` records messages for tests; production applications plug in
their own provider. A delivery failure is not an account-existence signal: the
service deliberately discards the error and answers the same way. A production
mailer should log or record its own failures; it cannot rely on the auth
service to surface them.

## Sessions and CSRF

- Sessions are opaque, server-side and use a random 256-bit id (64 hex
  characters).
- The backend stores only the SHA-256 digest of that id, never the cookie
  value. A leaked session table cannot be replayed as a cookie. This is a
  deliberate break from older releases: sessions created before this change
  are invalid, so users sign in once after the upgrade.
- The id and CSRF token rotate on sign-in, reset and explicit regeneration.
  The old store entry is retired on commit, so a fixed pre-login cookie never
  becomes authenticated.
- A password reset increments `session_version`; every older session then
  fails `CurrentUser`. The reset route also destroys the current session and
  revokes every remember token.
- `POST /auth/login` is registered explicitly. A trailing-slash request is not
  redirected into the login handler, so a form POST cannot become a GET or a
  cross-path redirect.
- The default backend is in memory. Every process has its own sessions; use
  `NewSessionStoreWithBackend` with a shared backend for more than one process.
  The reference PostgreSQL implementation is in
  [`auth/postgres`](auth/postgres/README.md).
  Its `Save` retires old ids and upserts the new record in one transaction.
- `Commit` returns an error and records it on `Session.Err`. Check it before
  writing a response. A backend failure never writes a new session cookie.
- Two concurrent requests that load the same session both save their own copy;
  the last commit wins. Keep per-request session writes independent, or use an
  application-level lock when two writes must be ordered.

## Optional one-click Google auth

Google auth costs nothing beyond a Google account. OAuth consent and web client
creation are free; the API calls used here are Google's OpenID userinfo and
token endpoints, not a paid API.

1. Create a Google Cloud project and configure the OAuth consent screen
   (External, Testing is fine for development; add yourself as a test user).
2. Create an OAuth client of type **Web application**.
3. Add `http://localhost:3000/auth/oauth/google/callback` and your production
   `https://your-app.example/auth/oauth/google/callback` as authorized redirect
   URIs.
4. Set the credentials in the environment and enable the provider:

```go
cfg.Google = &auth.GoogleConfig{
	ClientID:     os.Getenv("GOOGLE_CLIENT_ID"),
	ClientSecret: os.Getenv("GOOGLE_CLIENT_SECRET"),
	// RedirectURL can be omitted; it defaults to BaseURL + PathPrefix +
	// "/oauth/google/callback".
}
```

The login page then shows **Continue with Google**. The flow uses OAuth 2.0
authorization code + PKCE S256, keeps state and the verifier in the server-side
session, verifies `email_verified`, and stores the Google subject as the stable
identity. It does not adopt an existing password account from a matching
address: an anonymous callback whose verified email already belongs to a local
account is refused (409) and the user is told to sign in with the password, or
reset it if unknown, and connect Google from that account. A signed-in user may
connect Google only when the Google address matches the current account. A new
address creates a confirmed account. If Google changes the address of a linked
account, the local email moves to the new address when it is unused and reset,
confirmation, unlock and magic links for the old address are revoked; a
collision with another account is refused. Google's verified email satisfies
confirmation; a locked account never receives a session. If Google returns
`email_verified: false`, sign-in is refused.

To connect Google explicitly, a signed-in user opens
`{PathPrefix}/oauth/google/start`; the account page shows **Connect Google**
when the provider is configured and the account is not linked, and shows when
it is connected. A refused anonymous callback's error page links to password
reset, because a victim of email pre-registration may not know the password.

See `GOOGLE_SETUP.md` for a copy-paste brief for a free coding agent to walk a
human through the console and verify the callback.

## Security model

- Argon2id (19 MiB, 2 iterations), random salt, 15-character minimum.
- Opaque server-side sessions; id and CSRF token rotate on sign-in and reset.
  Regeneration retires the old store entry.
- CSRF on every state-changing route, in the form body or `X-CSRF-Token`.
  Comparison is constant-time.
- One-time tokens are random, expiring, single-use and stored as SHA-256
  digests. Remember tokens are hashed, reusable until expiry, and revoked by
  sign-out, password reset and lockout. Issuing a new remember token revokes
  the account's previous one, so only the most recent device stays remembered.
- Generic credential errors, dummy-hash verification for unknown emails, and
  generic reset/confirmation/unlock/magic responses. Google's stable subject is
  the identity; an anonymous Google callback never adopts a password account
  from a matching email. Explicit linking requires a signed-in account and a
  matching address; an unknown subject still creates a new account.
- Per-email throttling and account lockout. Lockout increments the session
  version and revokes remember tokens, so existing sessions stop working.
  The throttle map is capped at 4,096 keys and fails closed.
- HTML responses set `Cache-Control: no-store`, `Referrer-Policy: no-referrer`,
  `X-Frame-Options: DENY` and a restrictive CSP.
- IP tracking uses `X-Forwarded-For`, `X-Real-IP` or the socket peer. Only trust
  forwarding headers behind a proxy that overwrites them.
- The password hash, OAuth subject and session version are not in the JSON
  user view.

## Tests

```bash
cd go
go test ./...
go test -race ./...
go vet ./...
```

The 38 tests cover registration, duplicate emails, sign-in tracking, credential
enumeration, CSRF rejection, lockout and unlock, reset replay and expiry,
session revocation, confirmation, remember-me, magic links, throttling,
timeouts, the memory store, the HTTP surface, session regeneration, backend
expiry and failures, a session shared by two stores, and the Google link rules.
They use `httptest` and a cookie jar, not mocks of the HTTP layer.

## Performance

```bash
cd go
go test ./auth -run '^$' -bench . -benchmem
go test ./auth -run '^$' -bench . -benchmem -benchtime=3s
```

Reference run on Windows x86_64, Intel i5-11400, Go 1.27.5:

| Benchmark | ns/op | Allocations |
|---|---:|---:|
| `BenchmarkCurrentUser` | 571–589 | 2 |
| `BenchmarkCurrentUserParallel` | 438–461 | 2 |
| `BenchmarkPasswordSignIn` | 43,700,000 | 66 |

`CurrentUser` takes one `RLock` on the memory store and parses the stored
session version once with `strconv.Atoi`, then compares integers. It does not
format a version string on every request. On Go 1.25.7 this parity change did
not move the allocation count or the benchmark outside noise. The parallel
number is lower because the read lock is shared. Sign-in includes the
deliberate Argon2id cost
(19 MiB, two iterations); the benchmark is there to keep that cost visible,
not to suggest it should be reduced.

## Conformance runner and fixture

The Go host has a runner (`go/cmd/conformance`) and fixture (`go/cmd/conformance-fixture`) over the shared `conformance/cases` files. The fixture implements fixture spec v3 capabilities `http`, `model` and `clock`: in-memory tables, models, seed, `given`, `/posts`, `/files` and `/webhooks/test` from `conformance/fixture/spec.json`, the test clock, and the `go/auth` router with `/auth/api-tokens` backed by the `api_tokens` table (bearer tokens authenticate `GET /auth/session`). It does not implement audit, flags, mail, jobs or trace.

```bash
cd go
go test ./...
go build -o ../target/debug/go-conformance.exe ./cmd/conformance
go build -o ../target/debug/go-conformance-fixture.exe ./cmd/conformance-fixture
cd ..
target/debug/go-conformance.exe run --host go --cases conformance/cases --fixture "target/debug/go-conformance-fixture.exe --port 0" --report conformance/reports/go-local.json --filter auth.
target/debug/go-conformance.exe run --host go --cases conformance/cases --fixture "target/debug/go-conformance-fixture.exe --port 0" --report conformance/reports/go-local.json --filter orm.
target/debug/go-conformance.exe run --host go --cases conformance/cases --fixture "target/debug/go-conformance-fixture.exe --port 0" --report conformance/reports/go-local.json --filter orm. --level all
```

The runner passes 4/4 auth cases, 20/20 core ORM cases and 21/21 ORM cases with `--level all`; its `cases_hash` matches the iron runner's. Unfiltered `--level all` reports 25 passed, 0 failed and 10 skipped (audit/flags lack fixture capabilities; exit 3). GO-02 and GO-03 remain open.

## Documentation

- [`TUTORIAL.md`](TUTORIAL.md) — add auth to a Go application in 15 minutes.
- [`GUIDES.md`](GUIDES.md) — production store, mailer, proxy, API and testing
  guides.
- [`PORTING.md`](PORTING.md) — how the Go port was made and what it keeps from
  the Rust implementation.
- [`BLOG.md`](BLOG.md) — a blog post on why the port exists and what it costs.

## Scope for this release

This release is the core Devise surface for one application: registration, password
sign-in, shared server-side sessions, CSRF, password recovery, confirmation,
lockout, throttling, remember-me, tracking, magic links and optional Google.

These are deliberately out of scope, not unfinished: WebAuthn/passkeys, TOTP,
an administrator UI, account email editing, a provider table beyond Google,
durable SQL user stores, background mail queues and a built-in mail transport.
The `Store`, `Mailer`, `GoogleExchanger` and `SessionBackend` seams are where an
application adds them. A PostgreSQL session adapter is included for more than
one process; other shared stores use the same `SessionBackend` interface. The
HTML pages are deliberately plain; they are a working surface, not a design
system.

## License

MIT. See the repository's [`LICENSE`](../LICENSE).
